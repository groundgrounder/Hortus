import AppKit
import CoreText
import Foundation
import HortusApple
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M24Tests {
    private func makeTempDir(_ prefix: String = "hortus-m24") throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("\(prefix)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private func installedChineseBodyFamily(from bodyFamilies: [String]) -> String? {
        let preferred = ["PingFang SC", "Songti SC", "Hiragino Sans", "Heiti SC", "Kaiti SC"]
        for candidate in preferred {
            if let matched = bodyFamilies.first(where: { $0.caseInsensitiveCompare(candidate) == .orderedSame }) {
                return matched
            }
        }
        return nil
    }

    private func measuredAsciiAdvanceSpread(for font: NSFont) -> CGFloat {
        var chars: [UniChar] = Array("il1mW0".utf16)
        var glyphs = [CGGlyph](repeating: 0, count: chars.count)
        guard CTFontGetGlyphsForCharacters(font as CTFont, &chars, &glyphs, chars.count),
              glyphs.allSatisfy({ $0 != 0 }) else {
            return .greatestFiniteMagnitude
        }
        var advances = [CGSize](repeating: .zero, count: chars.count)
        CTFontGetAdvancesForGlyphs(font as CTFont, .horizontal, &glyphs, &advances, chars.count)
        let widths = advances.map(\.width)
        guard let lo = widths.min(), let hi = widths.max() else { return .greatestFiniteMagnitude }
        return hi - lo
    }

    // MARK: - A1. 字体枚举、等宽门禁、字重/斜体/级联回退与 TerminalFonts 兼容

    @Test func a1FontEnumerationExcludesHiddenAndKatexAndEnforcesTrueMonospace() throws {
        AppFonts.invalidateCache()
        let catalog = AppFonts.availableFamilies()

        #expect(!catalog.body.isEmpty)
        #expect(!catalog.monospaced.isEmpty)

        // 严格排序与无重复
        #expect(catalog.body == catalog.body.sorted { $0.localizedStandardCompare($1) == .orderedAscending })
        #expect(catalog.monospaced == catalog.monospaced.sorted { $0.localizedStandardCompare($1) == .orderedAscending })
        #expect(Set(catalog.body.map { $0.lowercased() }).count == catalog.body.count)
        #expect(Set(catalog.monospaced.map { $0.lowercased() }).count == catalog.monospaced.count)

        // 排除内部点前缀字体与 KaTeX_* 数学字体
        #expect(!catalog.body.contains { $0.hasPrefix(".") })
        #expect(!catalog.monospaced.contains { $0.hasPrefix(".") })
        #expect(!catalog.body.contains { $0.lowercased().hasPrefix("katex_") })
        #expect(!catalog.monospaced.contains { $0.lowercased().hasPrefix("katex_") })

        // monospaced 是 body 的真等宽子集，不含比例字体
        let bodySet = Set(catalog.body)
        #expect(Set(catalog.monospaced).isSubset(of: bodySet))
        for proportional in ["Times New Roman", "Georgia", "Helvetica", "Arial", "Lantinghei TC"] {
            #expect(!catalog.monospaced.contains(where: { $0.caseInsensitiveCompare(proportional) == .orderedSame }))
        }

        // 等宽列表每项均满足 .traitMonoSpace 且 ASCII 实测宽度差 <= 0.5 pt
        for family in catalog.monospaced {
            let resolved = try #require(AppFonts.installedMonospacedFont(family: family, size: 15))
            #expect(CTFontGetSymbolicTraits(resolved as CTFont).contains(.traitMonoSpace))
            #expect(measuredAsciiAdvanceSpread(for: resolved) <= 0.5)
        }

        // TerminalFonts 与 AppFonts 等宽列表同源
        #expect(TerminalFonts.monospacedFamilies() == catalog.monospaced)
    }

    @Test func a1BodyFontWeightsItalicsObliquenessAndSystemCascadeFallback() throws {
        let catalog = AppFonts.availableFamilies()
        let serif = try #require(catalog.body.first { $0.caseInsensitiveCompare("Georgia") == .orderedSame })

        // 西文衬线字体 Georgia：家族不漂移，粗体命中粗体特征，真斜体不叠加 .obliqueness
        for weight in [NSFont.Weight.regular, .medium, .semibold, .bold] {
            let upright = AppFonts.bodyFont(family: serif, size: 16, weight: weight, italic: false)
            #expect((upright.familyName ?? "").caseInsensitiveCompare(serif) == .orderedSame)
            #expect(upright.pointSize == 16)
            #expect(!AppFonts.hasItalicTrait(upright))

            let italic = AppFonts.bodyFont(family: serif, size: 16, weight: weight, italic: true)
            #expect((italic.familyName ?? "").caseInsensitiveCompare(serif) == .orderedSame)
            #expect(AppFonts.hasItalicTrait(italic))
        }
        let georgiaBold = AppFonts.bodyFont(family: serif, size: 16, weight: .bold, italic: false)
        #expect(CTFontGetSymbolicTraits(georgiaBold as CTFont).contains(.traitBold))

        let georgiaStyling = SourceStyling()
        georgiaStyling.installReading([], size: 16, bodyFont: serif, codeFont: nil)
        let georgiaItalicAttrs = georgiaStyling.style(SourceStyleMask.emphasis.rawValue)
        let georgiaItalicFont = try #require(georgiaItalicAttrs[.font] as? NSFont)
        #expect((georgiaItalicFont.familyName ?? "").caseInsensitiveCompare(serif) == .orderedSame)
        #expect(AppFonts.hasItalicTrait(georgiaItalicFont))
        #expect(georgiaItalicAttrs[.obliqueness] == nil)

        // CoreText 系统级联回退：西文字体遇到中文时自然回退到具备字形的系统字体
        let cjkText = "中文排版" as CFString
        let cascadedForCJK = CTFontCreateForString(
            AppFonts.bodyFont(family: serif, size: 16) as CTFont,
            cjkText,
            CFRange(location: 0, length: 4)
        )
        var cjkChar: UniChar = Array("中".utf16)[0]
        var cjkGlyph: CGGlyph = 0
        #expect(CTFontGetGlyphsForCharacters(cascadedForCJK, &cjkChar, &cjkGlyph, 1) && cjkGlyph != 0)

        // 中文字体（如 PingFang SC / Songti SC / Hiragino Sans）：家族不漂移，粗体命中，无真斜体时施加 .obliqueness = 0.12
        let cjkFamily = try #require(installedChineseBodyFamily(from: catalog.body))
        let cjkReg = AppFonts.bodyFont(family: cjkFamily, size: 15, weight: .regular, italic: false)
        let cjkSemi = AppFonts.bodyFont(family: cjkFamily, size: 15, weight: .semibold, italic: false)
        let cjkBold = AppFonts.bodyFont(family: cjkFamily, size: 15, weight: .bold, italic: false)
        let cjkItalic = AppFonts.bodyFont(family: cjkFamily, size: 15, weight: .regular, italic: true)
        #expect((cjkReg.familyName ?? "").caseInsensitiveCompare(cjkFamily) == .orderedSame)
        #expect((cjkSemi.familyName ?? "").caseInsensitiveCompare(cjkFamily) == .orderedSame)
        #expect((cjkBold.familyName ?? "").caseInsensitiveCompare(cjkFamily) == .orderedSame)
        #expect((cjkItalic.familyName ?? "").caseInsensitiveCompare(cjkFamily) == .orderedSame)
        #expect(CTFontGetSymbolicTraits(cjkBold as CTFont).contains(.traitBold))

        let cjkStyling = SourceStyling()
        cjkStyling.installReading([], size: 15, bodyFont: cjkFamily, codeFont: nil)
        let cjkItalicAttrs = cjkStyling.style(SourceStyleMask.emphasis.rawValue)
        let cjkStyledItalicFont = try #require(cjkItalicAttrs[.font] as? NSFont)
        #expect((cjkStyledItalicFont.familyName ?? "").caseInsensitiveCompare(cjkFamily) == .orderedSame)
        if AppFonts.hasItalicTrait(cjkStyledItalicFont) {
            #expect(cjkItalicAttrs[.obliqueness] == nil)
        } else {
            #expect((cjkItalicAttrs[.obliqueness] as? Double) == 0.12)
        }

        // 通知触发缓存失效后仍可重新解析
        NotificationCenter.default.post(
            name: Notification.Name(kCTFontManagerRegisteredFontsChangedNotification as String),
            object: nil
        )
        let afterInvalidate = AppFonts.bodyFont(family: serif, size: 16, weight: .regular)
        #expect((afterInvalidate.familyName ?? "").caseInsensitiveCompare(serif) == .orderedSame)
    }

    @Test func a1CodeAndTerminalMonospaceGateRejectsProportionalAndMissing() throws {
        let sfMonoName = NSFont.monospacedSystemFont(ofSize: 15, weight: .regular).fontName
        let missing = "DefinitelyMissingFont-\(UUID().uuidString)"

        #expect(AppFonts.bodyFontAvailability(family: nil) == .systemDefault)
        #expect(AppFonts.bodyFontAvailability(family: "   ") == .systemDefault)
        #expect(AppFonts.monospacedFontAvailability(family: nil) == .systemDefault)
        #expect(AppFonts.monospacedFontAvailability(family: "   ") == .systemDefault)

        // 未安装字体
        #expect(AppFonts.bodyFontAvailability(family: missing) == .notInstalled)
        #expect(AppFonts.monospacedFontAvailability(family: missing) == .notInstalled)
        #expect(AppFonts.codeFont(family: missing, size: 15).fontName == sfMonoName)
        #expect(TerminalFonts.font(family: missing, size: 15).fontName == sfMonoName)
        #expect(TerminalFonts.installedFont(family: missing, size: 15) == nil)

        // 已安装但非等宽字体（Georgia / Helvetica）
        for proportional in ["Georgia", "Helvetica"] {
            #expect(AppFonts.bodyFontAvailability(family: proportional) == .installed)
            #expect(AppFonts.monospacedFontAvailability(family: proportional) == .notMonospaced)
            #expect(AppFonts.codeFont(family: proportional, size: 15).fontName == sfMonoName)
            #expect(TerminalFonts.font(family: proportional, size: 15).fontName == sfMonoName)
            #expect(TerminalFonts.installedFont(family: proportional, size: 15) == nil)
        }

        // 禁止内部点前缀和 KaTeX_*
        #expect(AppFonts.bodyFontAvailability(family: ".AppleSystemUIFont") == .notInstalled)
        #expect(AppFonts.monospacedFontAvailability(family: "KaTeX_Main") == .notInstalled)

        // 已安装真等宽字体（Menlo）
        #expect(AppFonts.monospacedFontAvailability(family: "Menlo") == .installed)
        let menloCode = AppFonts.codeFont(family: "Menlo", size: 15)
        let menloTerm = TerminalFonts.font(family: "Menlo", size: 15)
        #expect((menloCode.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)
        #expect((menloTerm.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)
        #expect(TerminalFonts.installedFont(family: "Menlo", size: 15) != nil)
    }

    // MARK: - A2. 设置页闭环、配置持久化、诊断映射与三项独立性

    @Test func a2SettingsLoadFontsFilterAndIndependentPersistence() async throws {
        let root = try makeTempDir("hortus-m24-settings")
        defer { try? FileManager.default.removeItem(at: root) }
        let configDir = root.appendingPathComponent("config")
        let cacheDir = root.appendingPathComponent("cache")
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)

        let seedConfig = """
        # 顶部配置注释 keep-top
        font_size = 15.0 # 行内字号注释 keep-inline
        default_view = "reading"
        custom_unknown = { keep = [1, 2] }

        [[vault]]
        path = "/tmp/example-vault"

        [[agent.profiles]]
        id = "codex"
        name = "Codex"
        command = "/bin/sh"
        args = ["-c", "{guide}"]
        """
        let configURL = configDir.appendingPathComponent("config.toml")
        try seedConfig.write(to: configURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        await application.bootstrapCoreIfNeeded(core: core)

        let model = SettingsModel(application: application)
        await model.loadFonts()
        await model.load()

        // 后台一次性填充正文字体与等宽字体列表
        #expect(!model.fontsLoading)
        #expect(!model.bodyFontFamilies.isEmpty)
        #expect(!model.fontFamilies.isEmpty)
        #expect(Set(model.fontFamilies).isSubset(of: Set(model.bodyFontFamilies)))

        // 大小写不敏感筛选英文与本地化中文族名，并处理无匹配空态
        let georgiaHits = FontFamilyFilter.filter(
            families: model.bodyFontFamilies,
            query: "gEoRgIa",
            localizedNames: model.localizedFontNames
        )
        #expect(georgiaHits.contains { $0.caseInsensitiveCompare("Georgia") == .orderedSame })
        if let localizedPair = model.localizedFontNames.first(where: { $0.key != $0.value && model.bodyFontFamilies.contains($0.key) }) {
            let localizedHits = FontFamilyFilter.filter(
                families: model.bodyFontFamilies,
                query: localizedPair.value,
                localizedNames: model.localizedFontNames
            )
            #expect(localizedHits.contains(localizedPair.key))
        }
        let noHits = FontFamilyFilter.filter(
            families: model.bodyFontFamilies,
            query: "__NoFontMatchesThisQuery__",
            localizedNames: model.localizedFontNames
        )
        #expect(noHits.isEmpty)

        // 三项独立保存并保留文件注释、行内注释、未知键、[[vault]] 与 [[agent.profiles]]
        let codeCandidate = try #require(model.fontFamilies.first { $0.caseInsensitiveCompare("Menlo") == .orderedSame } ?? model.fontFamilies.first)
        let termCandidate = model.fontFamilies.first { $0.caseInsensitiveCompare("Courier New") == .orderedSame } ?? codeCandidate
        model.bodyFont = "Georgia"
        model.codeFont = codeCandidate
        model.terminalFont = termCandidate
        await model.save()
        #expect(!model.statusIsError)

        let savedAll = try String(contentsOf: configURL, encoding: .utf8)
        #expect(savedAll.contains("# 顶部配置注释 keep-top"))
        #expect(savedAll.contains("# 行内字号注释 keep-inline"))
        #expect(savedAll.contains("custom_unknown = { keep = [1, 2] }"))
        #expect(savedAll.contains("[[vault]]"))
        #expect(savedAll.contains("[[agent.profiles]]"))
        #expect(savedAll.contains("body_font = \"Georgia\""))
        #expect(savedAll.contains("code_font = \"\(codeCandidate)\""))
        #expect(savedAll.contains("terminal_font = \"\(termCandidate)\""))
        #expect(try core.bodyFont() == "Georgia")
        #expect(try core.codeFont() == codeCandidate)
        #expect(try core.terminalFont() == termCandidate)

        // 仅重置 bodyFont 为系统默认（nil）：只删除 body_font，其余两项与文件结构完好保留
        model.bodyFont = nil
        await model.save()
        #expect(!model.statusIsError)
        let afterBodyReset = try String(contentsOf: configURL, encoding: .utf8)
        #expect(!afterBodyReset.contains("body_font"))
        #expect(afterBodyReset.contains("code_font = \"\(codeCandidate)\""))
        #expect(afterBodyReset.contains("terminal_font = \"\(termCandidate)\""))
        #expect(afterBodyReset.contains("# 顶部配置注释 keep-top"))
        #expect(afterBodyReset.contains("[[agent.profiles]]"))

        // 仅重置 codeFont 为 nil：只删除 code_font，terminal_font 完好保留
        model.codeFont = nil
        await model.save()
        #expect(!model.statusIsError)
        let afterCodeReset = try String(contentsOf: configURL, encoding: .utf8)
        #expect(!afterCodeReset.contains("code_font"))
        #expect(afterCodeReset.contains("terminal_font = \"\(termCandidate)\""))
    }

    @Test func a2SettingsPreservesUnavailableAndNonMonospacedValuesAndMapsDiagnostics() async throws {
        let root = try makeTempDir("hortus-m24-diag")
        defer { try? FileManager.default.removeItem(at: root) }
        let configDir = root.appendingPathComponent("config")
        let cacheDir = root.appendingPathComponent("cache")
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)

        let configURL = configDir.appendingPathComponent("config.toml")
        try """
        font_size = 15.0
        default_view = "reading"
        body_font = "NonExistentBodyFontXYZ"
        code_font = "Georgia"
        terminal_font = "Helvetica"
        """.write(to: configURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        await application.bootstrapCoreIfNeeded(core: core)

        let model = SettingsModel(application: application)
        await model.load()

        #expect(model.bodyFont == "NonExistentBodyFontXYZ")
        #expect(model.bodyFontAvailability == .notInstalled)
        #expect(model.codeFont == "Georgia")
        #expect(model.codeFontAvailability == .notMonospaced)
        #expect(model.terminalFont == "Helvetica")
        #expect(model.terminalFontAvailability == .notMonospaced)
        #expect(model.terminalFontUnavailable)

        // 保存其他配置项时不静默丢弃原有字体值
        model.fontSize = 16.0
        await model.save()
        #expect(!model.statusIsError)
        let preserved = try String(contentsOf: configURL, encoding: .utf8)
        #expect(preserved.contains("body_font = \"NonExistentBodyFontXYZ\""))
        #expect(preserved.contains("code_font = \"Georgia\""))
        #expect(preserved.contains("terminal_font = \"Helvetica\""))

        // 非法控制符保存拒写与错误键本地化映射
        let genericFallback = L10n.string("Operation failed")
        let bodyInvalidText = L10n.macErrorKey("config.body_font_invalid")
        let codeInvalidText = L10n.macErrorKey("config.code_font_invalid")
        #expect(bodyInvalidText != genericFallback)
        #expect(codeInvalidText != genericFallback)
        #expect(bodyInvalidText != codeInvalidText)

        model.bodyFont = "Georgia\nInjected"
        await model.save()
        #expect(model.statusIsError)
        #expect(model.statusMessage == bodyInvalidText)

        model.bodyFont = "Georgia"
        model.codeFont = "Menlo\rInjected"
        await model.save()
        #expect(model.statusIsError)
        #expect(model.statusMessage == codeInvalidText)

        // TOML 非字符串类型诊断加载
        try """
        font_size = 15.0
        default_view = "reading"
        body_font = 123
        code_font = true
        """.write(to: configURL, atomically: true, encoding: .utf8)
        await model.load()
        #expect(model.diagnostics.contains("config.body_font_invalid"))
        #expect(model.diagnostics.contains("config.code_font_invalid"))
    }

    // MARK: - A3. 全视图热生效、阅读↔编辑零跳动与作用域隔离

    @Test func a3BootstrapAndLiveBroadcastSyncFolderAndStandaloneWithoutResettingTerminal() async throws {
        let root = try makeTempDir("hortus-m24-broadcast")
        defer { try? FileManager.default.removeItem(at: root) }
        let configDir = root.appendingPathComponent("config")
        let cacheDir = root.appendingPathComponent("cache")
        let standaloneFile = root.appendingPathComponent("config-sample.toml")
        try FileManager.default.createDirectory(at: configDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        try "title = \"Hortus\"\nport = 8080\n".write(to: standaloneFile, atomically: true, encoding: .utf8)

        let configURL = configDir.appendingPathComponent("config.toml")
        try """
        font_size = 15.0
        default_view = "reading"
        body_font = "Georgia"
        code_font = "Menlo"
        terminal_font = "Courier New"
        """.write(to: configURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        let application = ApplicationWorkspace()
        await application.bootstrapCoreIfNeeded(core: core)

        // 启动加载同步至 ApplicationWorkspace 与初始文件夹 Workspace
        #expect(application.bodyFont == "Georgia")
        #expect(application.codeFont == "Menlo")
        #expect(application.terminalFont == "Courier New")
        #expect(application.initial.workspace.bodyFont == "Georgia")
        #expect(application.initial.workspace.codeFont == "Menlo")
        #expect(application.initial.workspace.terminalFont == "Courier New")

        // 新建第二个文件夹窗口与单文件轻量窗，均继承当前配置
        let secondRecord = WindowRecord(layout: application.makeLayout())
        application.configure(secondRecord)
        application.records.append(secondRecord)
        #expect(secondRecord.workspace.bodyFont == "Georgia")
        #expect(secondRecord.workspace.codeFont == "Menlo")

        let outcome = await OpenRouter.routeSingle(path: standaloneFile.path, in: application)
        guard case let .openedStandaloneWindow(controllerID) = outcome,
              let standalone = application.standaloneRecords.first(where: { $0.id == controllerID }) else {
            Issue.record("Expected standalone window to open")
            return
        }
        defer {
            Task { await application.closeStandaloneAfterPromotion(standalone) }
        }
        #expect(standalone.bodyFont == "Georgia")
        #expect(standalone.codeFont == "Menlo")

        // 挂载终端视图，验证保存正文/代码字体变更时不重置终端视图也不改终端字体
        let termSession = TerminalSession()
        let termView = HortusTerminalView(frame: CGRect(x: 0, y: 0, width: 500, height: 180), session: termSession)
        termSession.attach(termView, fontSize: 15, terminalFont: "Courier New")
        let termFontBefore = termView.font.fontName

        let model = SettingsModel(application: application)
        await model.load()
        let nextBody = "Baskerville"
        let nextCode = "Monaco"
        model.bodyFont = nextBody
        model.codeFont = nextCode
        await model.save()
        #expect(!model.statusIsError)

        // 全部文件夹窗与轻量窗同步热生效
        #expect(application.bodyFont == nextBody)
        #expect(application.codeFont == nextCode)
        #expect(application.terminalFont == "Courier New")
        #expect(application.initial.workspace.bodyFont == nextBody)
        #expect(application.initial.workspace.codeFont == nextCode)
        #expect(secondRecord.workspace.bodyFont == nextBody)
        #expect(secondRecord.workspace.codeFont == nextCode)
        #expect(standalone.bodyFont == nextBody)
        #expect(standalone.codeFont == nextCode)

        // 终端视图与终端字体未受影响
        #expect(application.initial.workspace.terminalFont == "Courier New")
        #expect(termView.font.fontName == termFontBefore)
    }

    @Test func a3MarkdownReadingEditingLivePreviewSourceModeMetricsAndHotReload() async throws {
        _ = NSApplication.shared
        let root = try makeTempDir("hortus-m24-md")
        defer { try? FileManager.default.removeItem(at: root) }
        let vault = root.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)

        let noteContent = """
        ---
        title: Typography Check
        tags: [fonts, design]
        ---

        # Heading One 标题

        Regular prose with `inlineCode()` and **bold** plus *italic*.

        > [!note] Callout Heading
        > Callout body text.

        ```swift
        let answer = 42
        ```
        """
        let noteURL = vault.appendingPathComponent("sample.md")
        try noteContent.write(to: noteURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: root.appendingPathComponent("config").path,
            cache: root.appendingPathComponent("cache").path
        )
        let session = try core.openDocument(vault: vault.path, path: "sample.md")
        let io = DocumentIO(session: session, url: noteURL)
        let initial = try session.initial()
        let document = NoteDocument(io: io, initial: initial)
        let service = DiagramService()

        let windowSize = NSSize(width: 900, height: 640)
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: windowSize),
            styleMask: [.titled, .resizable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false

        // 1. 阅读态初始使用 Georgia + Menlo
        let readingScroll = DiagramScrollView(frame: NSRect(origin: .zero, size: windowSize))
        let readingView = DiagramTextView(diagramLayout: true)
        readingView.isReading = true
        readingView.isEditable = false
        readingView.isRichText = true
        readingView.textContainerInset = NSSize(width: 30, height: 24)
        readingView.textContainer?.lineFragmentPadding = 0
        readingView.textContainer?.widthTracksTextView = true
        readingView.frame = NSRect(origin: .zero, size: windowSize)
        readingScroll.documentView = readingView
        let readingCoord = ReadingText.Coordinator()
        readingCoord.view = readingView
        readingView.readingCoordinator = readingCoord
        window.contentView = readingScroll
        window.layoutIfNeeded()

        func waitReadingReady() async throws {
            let deadline = ContinuousClock.now + .seconds(5)
            while (readingCoord.pending || readingCoord.model == nil), ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(15))
            }
            readingView.layoutSubtreeIfNeeded()
        }

        readingCoord.update(ReadingText(
            document: document,
            path: "sample.md",
            vault: vault.path,
            fontSize: 15,
            service: service,
            core: core,
            openSource: { _, _ in },
            remember: { _, _ in },
            bodyFont: "Georgia",
            codeFont: "Menlo"
        ))
        try await waitReadingReady()

        let readingBodyFont = try #require(readingCoord.styling.style(0)[.font] as? NSFont)
        let readingHeadingFont = try #require(readingCoord.styling.style(1 << 24)[.font] as? NSFont)
        let readingCalloutFont = try #require(readingCoord.styling.style(SourceStyleMask.calloutTitle.rawValue)[.font] as? NSFont)
        let readingInlineCodeFont = try #require(readingCoord.styling.style(SourceStyleMask.inlineCode.rawValue)[.font] as? NSFont)
        let readingCodeBlockFont = try #require(readingCoord.styling.style(SourceStyleMask.codeBlock.rawValue)[.font] as? NSFont)

        #expect((readingBodyFont.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)
        #expect((readingHeadingFont.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)
        #expect((readingCalloutFont.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)
        #expect((readingInlineCodeFont.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)
        #expect((readingCodeBlockFont.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)

        // Frontmatter 摘要条高度度量同源
        let expectedPropHeight = MacTypography.propertiesLineHeight(fontSize: 15, bodyFont: "Georgia")
        let readingFrag = NoteLayoutFragment(textElement: NSTextElement(), range: nil)
        readingView.configure(readingFrag, at: 0)
        #expect(readingFrag.bodyFontFamily == "Georgia")
        #expect(readingFrag.codeFontFamily == "Menlo")
        #expect(readingFrag.replacement?.height == expectedPropHeight)
        let readingExtraLine = readingFrag.extraLineHeight

        // 2. 编辑态（实时预览 + 源码模式）：与阅读态字体族和行高度量一致
        let editingScroll = DiagramScrollView(frame: NSRect(origin: .zero, size: windowSize))
        let editingView = DiagramTextView(diagramLayout: true)
        editingView.isReading = false
        editingView.isRichText = false
        editingView.textContainerInset = NSSize(width: 30, height: 24)
        editingView.textContainer?.lineFragmentPadding = 0
        editingView.textContainer?.widthTracksTextView = true
        editingView.frame = NSRect(origin: .zero, size: windowSize)
        editingScroll.documentView = editingView
        let editingCoord = NoteText.EditorCoordinator()
        editingCoord.view = editingView
        editingView.editingCoordinator = editingCoord
        window.contentView = editingScroll
        window.layoutIfNeeded()

        func waitEditingReady() async throws {
            let deadline = ContinuousClock.now + .seconds(5)
            while (editingCoord.styling.pending || editingCoord.styling.runs.isEmpty || editingView.diagramPending),
                  ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(15))
            }
            editingView.layoutSubtreeIfNeeded()
        }

        editingCoord.update(NoteText(
            text: noteContent,
            path: "sample.md",
            vault: vault.path,
            fontSize: 15,
            service: service,
            core: core,
            document: document,
            sourceMode: false,
            remember: { _, _ in },
            bodyFont: "Georgia",
            codeFont: "Menlo"
        ))
        try await waitEditingReady()

        let editingBodyFont = try #require(editingCoord.styling.style(0)[.font] as? NSFont)
        let editingCodeFont = try #require(editingCoord.styling.style(SourceStyleMask.codeBlock.rawValue)[.font] as? NSFont)
        #expect(editingBodyFont.fontName == readingBodyFont.fontName)
        #expect(editingCodeFont.fontName == readingCodeBlockFont.fontName)

        let editingFrag = NoteLayoutFragment(textElement: NSTextElement(), range: nil)
        editingView.configure(editingFrag, at: 0)
        #expect(abs(editingFrag.extraLineHeight - readingExtraLine) < 0.01)

        // 3. 热切换字体（即使文档未变）：实时预览与源码模式均即时生效
        let appsBefore = editingCoord.styling.applications
        editingCoord.update(NoteText(
            text: noteContent,
            path: "sample.md",
            vault: vault.path,
            fontSize: 15,
            service: service,
            core: core,
            document: document,
            sourceMode: true,
            remember: { _, _ in },
            bodyFont: "Baskerville",
            codeFont: "Monaco"
        ))
        let deadline = ContinuousClock.now + .seconds(5)
        while editingCoord.styling.applications <= appsBefore, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        let updatedSourceBody = try #require(editingCoord.styling.style(0)[.font] as? NSFont)
        let updatedCode = try #require(editingCoord.styling.style(SourceStyleMask.inlineCode.rawValue)[.font] as? NSFont)
        // M1 契约：源码模式统一使用单字号等宽代码字体，切回实时预览立即恢复正文比例字体。
        #expect((updatedSourceBody.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)
        #expect((updatedCode.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)
        #expect((editingView.font?.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)

        let liveAppsBefore = editingCoord.styling.applications
        editingCoord.update(NoteText(
            text: noteContent,
            path: "sample.md",
            vault: vault.path,
            fontSize: 15,
            service: service,
            core: core,
            document: document,
            sourceMode: false,
            remember: { _, _ in },
            bodyFont: "Baskerville",
            codeFont: "Monaco"
        ))
        let liveDeadline = ContinuousClock.now + .seconds(5)
        while editingCoord.styling.applications <= liveAppsBefore, ContinuousClock.now < liveDeadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        let updatedBody = try #require(editingCoord.styling.style(0)[.font] as? NSFont)
        #expect((updatedBody.familyName ?? "").caseInsensitiveCompare("Baskerville") == .orderedSame)
        #expect((editingView.font?.familyName ?? "").caseInsensitiveCompare("Baskerville") == .orderedSame)

        // 切回阅读态并热更新字体
        window.contentView = readingScroll
        window.layoutIfNeeded()
        let rendersBefore = readingView.layoutRenderCount
        readingCoord.update(ReadingText(
            document: document,
            path: "sample.md",
            vault: vault.path,
            fontSize: 15,
            service: service,
            core: core,
            openSource: { _, _ in },
            remember: { _, _ in },
            bodyFont: "Baskerville",
            codeFont: "Monaco"
        ))
        let readingDeadline = ContinuousClock.now + .seconds(5)
        while readingView.layoutRenderCount <= rendersBefore, ContinuousClock.now < readingDeadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        let updatedReadingBody = try #require(readingCoord.styling.style(0)[.font] as? NSFont)
        let updatedReadingCode = try #require(readingCoord.styling.style(SourceStyleMask.codeBlock.rawValue)[.font] as? NSFont)
        #expect((updatedReadingBody.familyName ?? "").caseInsensitiveCompare("Baskerville") == .orderedSame)
        #expect((updatedReadingCode.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)

        readingCoord.detach()
        editingCoord.detach()
    }

    @Test func a3TableCanvasOptimisticEditorMediaReuseEmbedKeyPlainTextAndMathIsolation() async throws {
        _ = NSApplication.shared
        let root = try makeTempDir("hortus-m24-views")
        defer { try? FileManager.default.removeItem(at: root) }
        let vault = root.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)

        // 1. 表格渲染、乐观更新、格内编辑器与 MediaView.canReuse
        let tableNote = """
        | Column A | Column B |
        | --- | --- |
        | Plain cell | `codeCell` |
        """
        let tableURL = vault.appendingPathComponent("table.md")
        try tableNote.write(to: tableURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: root.appendingPathComponent("config").path,
            cache: root.appendingPathComponent("cache").path
        )
        let tableSession = try core.openDocument(vault: vault.path, path: "table.md")
        let mediaBlocks = try tableSession.mediaBlocks(width: 720, size: 15)
        let tableBlock = try #require(mediaBlocks.first { !$0.columns.isEmpty })
        let preparedTable = PreparedMedia(block: tableBlock, imageSize: .zero, reason: "", version: "1", math: [])

        let mediaView = MediaView(
            preparedTable,
            width: 720,
            size: 15,
            vault: vault.path,
            bodyFont: "Georgia",
            codeFont: "Menlo"
        )
        let canvas = try #require(mediaView.tableCanvas)
        let headerFont = try #require(canvas.inspectionAttributedTexts[0].attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        let bodyCellFont = try #require(canvas.inspectionAttributedTexts[2].attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        let codeCellFont = try #require(canvas.inspectionAttributedTexts[3].attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect((headerFont.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)
        #expect((bodyCellFont.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)
        #expect((codeCellFont.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)

        // MediaView.canReuse 对 bodyFont 或 codeFont 变更均返回 false
        #expect(mediaView.canReuse(for: preparedTable, width: 720, size: 15, vault: vault.path, knowledgeVersion: 0, bodyFont: "Georgia", codeFont: "Menlo"))
        #expect(!mediaView.canReuse(for: preparedTable, width: 720, size: 15, vault: vault.path, knowledgeVersion: 0, bodyFont: "Baskerville", codeFont: "Menlo"))
        #expect(!mediaView.canReuse(for: preparedTable, width: 720, size: 15, vault: vault.path, knowledgeVersion: 0, bodyFont: "Georgia", codeFont: "Monaco"))

        // 乐观更新保持自定义字体
        let optimisticModel = TableModel(
            prefix: "",
            lineEnding: "\n",
            hasTrailingNewline: true,
            alignments: [.left, .left],
            rows: [["Column A", "Column B"], ["Updated cell", "Second"]]
        )
        canvas.applyOptimistic(model: optimisticModel, activeCell: TableCellCoord(row: 1, column: 0))
        let optFont = try #require(canvas.inspectionAttributedTexts[2].attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect((optFont.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)

        // 格内编辑器 configureStyle 应用自定义正文字体
        let cellEditor = TableCellEditorTextView()
        cellEditor.configureStyle(fontSize: 15, bodyFont: "Georgia", isHeader: false, alignment: .left)
        #expect((cellEditor.font?.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)
        cellEditor.configureStyle(fontSize: 15, bodyFont: "Baskerville", isHeader: true, alignment: .left)
        #expect((cellEditor.font?.familyName ?? "").caseInsensitiveCompare("Baskerville") == .orderedSame)
        #expect(CTFontGetSymbolicTraits(try #require(cellEditor.font) as CTFont).contains(.traitBold))

        // 2. EmbedRequest.ReuseKey 随 bodyFont 与 codeFont 变化失效
        try "# Child\n\nEmbedded body.\n".write(to: vault.appendingPathComponent("child.md"), atomically: true, encoding: .utf8)
        let handle = try core.openVault(path: vault.path)
        defer { handle.close() }
        let service = DiagramService()
        let baseEmbed = EmbedRequest(
            source: "table.md", target: "child", heading: nil, alias: nil,
            ancestors: ["table.md"], depth: 0, handle: handle, vault: vault.path,
            width: 720, size: 15, dark: false, service: service, mathService: .shared,
            knowledgeVersion: 1, bodyFont: "Georgia", codeFont: "Menlo"
        )
        let bodyChangedEmbed = EmbedRequest(
            source: "table.md", target: "child", heading: nil, alias: nil,
            ancestors: ["table.md"], depth: 0, handle: handle, vault: vault.path,
            width: 720, size: 15, dark: false, service: service, mathService: .shared,
            knowledgeVersion: 1, bodyFont: "Baskerville", codeFont: "Menlo"
        )
        let codeChangedEmbed = EmbedRequest(
            source: "table.md", target: "child", heading: nil, alias: nil,
            ancestors: ["table.md"], depth: 0, handle: handle, vault: vault.path,
            width: 720, size: 15, dark: false, service: service, mathService: .shared,
            knowledgeVersion: 1, bodyFont: "Georgia", codeFont: "Monaco"
        )
        #expect(baseEmbed.reuseKey != bodyChangedEmbed.reuseKey)
        #expect(baseEmbed.reuseKey != codeChangedEmbed.reuseKey)

        // 内嵌笔记卡片正文采用自定义正文字体
        let preparedEmbed = try #require(await EmbedRenderer.shared.prepare(baseEmbed))
        let embeddedReading = EmbeddedReadingView(prepared: preparedEmbed, request: baseEmbed)
        embeddedReading.start()
        #expect(embeddedReading.inspectionTextView.bodyFontFamily == "Georgia")
        #expect(embeddedReading.inspectionTextView.codeFontFamily == "Menlo")
        let embedBodyFont = try #require(embeddedReading.inspectionTextView.sourceStyling?.style(0)[.font] as? NSFont)
        #expect((embedBodyFont.familyName ?? "").caseInsensitiveCompare("Georgia") == .orderedSame)
        embeddedReading.cancel()

        // 3. 全部 7 种伴随纯文本后缀（阅读 + 编辑）及单文件轻量窗遵循 codeFont
        let plainExtensions = ["txt", "yaml", "yml", "toml", "json", "csv", "tsv"]
        for ext in plainExtensions {
            #expect(HortusFile.isPlainText("demo.\(ext)"))
            let attrs = PlainTextStyling.baseAttributes(fontSize: 15, codeFont: "Menlo")
            let plainFont = try #require(attrs[.font] as? NSFont)
            #expect((plainFont.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)
        }

        // 单文件轻量窗打开 .toml 文件验证编辑态与热更新
        let tomlURL = root.appendingPathComponent("standalone.toml")
        try "name = \"hortus\"\nenabled = true\n".write(to: tomlURL, atomically: true, encoding: .utf8)
        let tomlSession = try core.openStandaloneDocument(path: tomlURL.path)
        let tomlIO = DocumentIO(session: tomlSession, url: tomlURL)
        let tomlDoc = NoteDocument(io: tomlIO, initial: try tomlSession.initial(), standaloneDisplayPath: tomlURL.path)
        tomlDoc.reading = false

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 700, height: 500),
            styleMask: [.titled, .resizable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        let plainScroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: 700, height: 500))
        let plainView = DiagramTextView(diagramLayout: true)
        plainView.frame = plainScroll.bounds
        plainScroll.documentView = plainView
        let plainCoord = NoteText.EditorCoordinator()
        plainCoord.view = plainView
        plainView.editingCoordinator = plainCoord
        window.contentView = plainScroll
        window.layoutIfNeeded()

        plainCoord.update(NoteText(
            text: tomlDoc.text,
            path: tomlURL.path,
            vault: root.path,
            fontSize: 15,
            service: service,
            core: nil,
            document: tomlDoc,
            remember: { _, _ in },
            bodyFont: "Georgia",
            codeFont: "Menlo"
        ))
        let plainDeadline = ContinuousClock.now + .seconds(5)
        while plainCoord.styling.applications == 0, ContinuousClock.now < plainDeadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect((plainView.font?.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)
        let typingFont1 = try #require(plainView.sourceTypingAttributes?[.font] as? NSFont)
        #expect((typingFont1.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)

        // 热更新代码字体至 Monaco
        let plainAppsBefore = plainCoord.styling.applications
        plainCoord.update(NoteText(
            text: tomlDoc.text,
            path: tomlURL.path,
            vault: root.path,
            fontSize: 15,
            service: service,
            core: nil,
            document: tomlDoc,
            remember: { _, _ in },
            bodyFont: "Georgia",
            codeFont: "Monaco"
        ))
        let plainDeadline2 = ContinuousClock.now + .seconds(5)
        while plainCoord.styling.applications <= plainAppsBefore, ContinuousClock.now < plainDeadline2 {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect((plainView.font?.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)
        let typingFont2 = try #require(plainView.sourceTypingAttributes?[.font] as? NSFont)
        #expect((typingFont2.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)
        plainCoord.detach()

        // 4. 行内数学公式基线 bodyAscent 随 bodyFont 刷新，且 KaTeX 字形与 Mermaid 字体不受影响
        let mathSource = "Formula $x^2 + y^2 = z^2$ inline.\n"
        let mathURL = vault.appendingPathComponent("math.md")
        try mathSource.write(to: mathURL, atomically: true, encoding: .utf8)
        let mathSession = try core.openDocument(vault: vault.path, path: "math.md")
        let rawMath = try mathSession.mathBlocks()
        let preparedMath = await MathService.shared.prepare(rawMath, source: mathSource, size: 15, width: 600, displayText: mathSource)
        let inlinePrepared = try #require(preparedMath.first { !$0.block.block })
        let noteMath = NoteMath(range: NSRange(location: 8, length: 1), prepared: inlinePrepared, offset: 0)

        let mathHost = DiagramTextView(diagramLayout: true)
        mathHost.bodyFontFamily = "Georgia"
        mathHost.installInlineMath([noteMath], width: 600, size: 15)
        let attGeorgia = try #require(mathHost.inlineMath[8])
        let georgiaAscent = Double(AppFonts.bodyFont(family: "Georgia", size: 15).ascender)
        #expect(abs(attGeorgia.bodyAscent - georgiaAscent) < 0.01)

        // 换用上升高度明显不同的字体族时，InlineMathAttachment 不复用旧 bodyAscent
        let otherFamily = "Hiragino Sans"
        let otherAscent = Double(AppFonts.bodyFont(family: otherFamily, size: 15).ascender)
        mathHost.bodyFontFamily = otherFamily
        mathHost.installInlineMath([noteMath], width: 600, size: 15)
        let attOther = try #require(mathHost.inlineMath[8])
        #expect(abs(attOther.bodyAscent - otherAscent) < 0.01)
        if abs(otherAscent - georgiaAscent) > 0.05 {
            #expect(attOther !== attGeorgia)
        }
        // RaTeX 绘制字形本身保留 KaTeX 专用字族，不受 bodyFont 影响
        if let mathScene = inlinePrepared.math {
            let glyphFamilies: [String] = mathScene.drawing.compactMap { item in
                if case let .glyph(ctFont, _, _, _, _) = item {
                    return CTFontCopyFamilyName(ctFont) as String
                }
                return nil
            }
            #expect(!glyphFamilies.isEmpty)
            #expect(glyphFamilies.allSatisfy { $0.hasPrefix("KaTeX_") })
        }

        // 5. 阅读态伴随纯文本随 codeFont 热生效，且内嵌失败图源码回退使用 codeFont
        let plainReadScroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: 700, height: 500))
        let plainReadView = DiagramTextView(diagramLayout: true)
        plainReadView.isReading = false
        plainReadView.isEditable = false
        plainReadView.isRichText = false
        plainReadView.frame = plainReadScroll.bounds
        plainReadScroll.documentView = plainReadView
        let plainReadCoord = NoteText.EditorCoordinator()
        plainReadCoord.view = plainReadView
        plainReadView.editingCoordinator = plainReadCoord
        window.contentView = plainReadScroll
        window.layoutIfNeeded()

        plainReadCoord.update(NoteText(
            text: tomlDoc.text,
            path: tomlURL.path,
            vault: root.path,
            fontSize: 15,
            service: service,
            core: nil,
            document: tomlDoc,
            sourceMode: false,
            readOnlySource: true,
            remember: { _, _ in },
            bodyFont: "Georgia",
            codeFont: "Menlo"
        ))
        let plainReadDeadline1 = ContinuousClock.now + .seconds(5)
        while plainReadCoord.styling.appliedRevision != tomlDoc.revision, ContinuousClock.now < plainReadDeadline1 {
            try await Task.sleep(for: .milliseconds(15))
        }
        let readPlainFont1 = try #require(plainReadView.textStorage?.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect((readPlainFont1.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)

        let plainReadAppsBefore = plainReadCoord.styling.applications
        plainReadCoord.update(NoteText(
            text: tomlDoc.text,
            path: tomlURL.path,
            vault: root.path,
            fontSize: 15,
            service: service,
            core: nil,
            document: tomlDoc,
            sourceMode: false,
            readOnlySource: true,
            remember: { _, _ in },
            bodyFont: "Georgia",
            codeFont: "Monaco"
        ))
        let plainReadDeadline2 = ContinuousClock.now + .seconds(5)
        while plainReadCoord.styling.applications <= plainReadAppsBefore, ContinuousClock.now < plainReadDeadline2 {
            try await Task.sleep(for: .milliseconds(15))
        }
        let readPlainFont2 = try #require(plainReadView.textStorage?.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect((readPlainFont2.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)
        plainReadCoord.detach()

        // 嵌入失败 Mermaid 图的源码回退框使用 codeFont
        try "flowchart TD\n    A --> [\n".write(to: vault.appendingPathComponent("broken.mmd"), atomically: true, encoding: .utf8)
        let brokenReq = EmbedRequest(
            source: "table.md", target: "broken.mmd", heading: nil, alias: nil,
            ancestors: ["table.md"], depth: 0, handle: handle, vault: vault.path,
            width: 600, size: 15, dark: false, service: service, mathService: .shared,
            knowledgeVersion: 2, bodyFont: "Georgia", codeFont: "Menlo"
        )
        let brokenCard = EmbeddedNoteView(brokenReq)
        let brokenDeadline = ContinuousClock.now + .seconds(5)
        while brokenCard.inspectionKind == nil, ContinuousClock.now < brokenDeadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        func findFirstTextView(in rootView: NSView) -> NSTextView? {
            if let tv = rootView as? NSTextView { return tv }
            for sub in rootView.subviews {
                if let found = findFirstTextView(in: sub) { return found }
            }
            return nil
        }
        if let fallbackTextView = findFirstTextView(in: brokenCard) {
            #expect((fallbackTextView.font?.familyName ?? "").caseInsensitiveCompare("Menlo") == .orderedSame)
        }
        brokenCard.cancel()

        // 6. Mermaid 图表布局尺寸不受 bodyFont / codeFont 配置影响
        let diagramSource = "flowchart TD\n    A[Start] --> B[End]\n"
        let blocks = try await service.blocks(source: diagramSource, mmd: true, vault: vault.path, note: "flow.mmd", core: core)
        let rendered = await service.render(source: diagramSource, mmd: true, blocks: blocks, width: 600, dark: false)
        let scene = try #require(rendered.first?.prepared?.scene)
        #expect(scene.width > 0 && scene.height > 0)
    }
}
