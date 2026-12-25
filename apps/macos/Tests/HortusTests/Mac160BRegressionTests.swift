import AppKit
import CoreGraphics
import Foundation
import HortusApple
import HortusCore
import ImageIO
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct Mac160BRegressionTests {
    private static func makeTempDir(_ prefix: String) throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("\(prefix)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private static func writePNG(to url: URL, width: Int = 32, height: Int = 24) throws {
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else {
            throw CocoaError(.fileWriteUnknown)
        }
        ctx.setFillColor(CGColor(red: 0.2, green: 0.45, blue: 0.72, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
        guard let cgImage = ctx.makeImage(),
              let dest = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil) else {
            throw CocoaError(.fileWriteUnknown)
        }
        CGImageDestinationAddImage(dest, cgImage, nil)
        guard CGImageDestinationFinalize(dest) else {
            throw CocoaError(.fileWriteUnknown)
        }
    }

    private static func sourcesRoot() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/Hortus")
    }

    private static func macosPackageRoot() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    // MARK: - A1(1) 源码模式等宽单字号、纯文本宿主与共享内联只读表面（M1）

    @Test func a1SourceModeSingleSizeMonospaceAndRestoreLivePreview() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let root = try Self.makeTempDir("hortus-160b-m1-source")
        defer { try? FileManager.default.removeItem(at: root) }
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)

        let noteContent = """
        # Title One

        ## Title Two

        ### Title Three

        Normal paragraph with **bold** and `code`.

        ```swift
        let answer = 42
        ```
        """
        let noteURL = vault.appendingPathComponent("source-contract.md")
        try noteContent.write(to: noteURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: root.appendingPathComponent("config").path,
            cache: root.appendingPathComponent("cache").path
        )
        let session = try core.openDocument(vault: vault.path, path: "source-contract.md")
        let document = NoteDocument(io: DocumentIO(session: session, url: noteURL), initial: try session.initial())
        defer { document.stopForShutdown() }
        let service = DiagramService()

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 760, height: 520),
            styleMask: [.titled, .resizable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        defer { window.close() }

        let scroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: 760, height: 520))
        let view = DiagramTextView(diagramLayout: true)
        view.isReading = false
        view.isSelectable = true
        view.isRichText = false
        view.textContainerInset = NSSize(width: 24, height: 20)
        view.textContainer?.widthTracksTextView = true
        view.frame = NSRect(x: 0, y: 0, width: 760, height: 520)
        scroll.documentView = view
        let coord = NoteText.EditorCoordinator()
        coord.view = view
        view.editingCoordinator = coord
        defer { coord.detach() }
        window.contentView = scroll
        TestWindowSupport.present(window)

        let fontSize = 15.0
        let expectedLineSpacing = PlainTextStyling.paragraphStyle(fontSize: fontSize).lineSpacing
        let ns = noteContent as NSString

        func mountAndWait(sourceMode: Bool, readOnlySource: Bool) async throws {
            let before = coord.styling.applications
            coord.update(NoteText(
                text: noteContent,
                path: "source-contract.md",
                vault: vault.path,
                fontSize: fontSize,
                service: service,
                core: core,
                document: document,
                sourceMode: sourceMode,
                readOnlySource: readOnlySource,
                remember: { _, _ in },
                bodyFont: "Baskerville",
                codeFont: "Monaco"
            ))
            let deadline = ContinuousClock.now + .seconds(5)
            while (coord.styling.applications <= before || coord.styling.appliedRevision != document.revision),
                  ContinuousClock.now < deadline {
                window.layoutIfNeeded()
                view.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(10))
            }
        }

        func verifySourceModeSingleSize(storage: DiagramContentStorage) throws {
            let probes = ["# Title One", "## Title Two", "### Title Three", "Normal paragraph", "\n\n", "let answer = 42"]
            for needle in probes {
                let loc = ns.range(of: needle).location
                try #require(loc != NSNotFound)
                let probeOffset = needle == "\n\n" ? loc + 1 : loc
                let paraRange = ns.paragraphRange(for: NSRange(location: probeOffset, length: 0))
                let para = try #require(storage.textContentStorage(storage, textParagraphWith: paraRange))
                let attr = para.attributedString
                let font = try #require(attr.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
                let style = try #require(attr.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
                #expect(font.isFixedPitch, "源码模式[\(needle)]必须为等宽字体")
                #expect((font.familyName ?? "").caseInsensitiveCompare("Monaco") == .orderedSame)
                #expect(abs(font.pointSize - fontSize) < 0.01, "源码模式[\(needle)]字号应严格等于 \(fontSize)，实测 \(font.pointSize)")
                #expect(abs(style.lineSpacing - expectedLineSpacing) < 0.01, "源码模式[\(needle)]行距应统一为 \(expectedLineSpacing)")
                #expect(style.paragraphSpacingBefore == 0)
                #expect(style.paragraphSpacing == 0)
            }
        }

        // 1. 只读源码模式（reading && sourceMode）
        try await mountAndWait(sourceMode: true, readOnlySource: true)
        #expect(!view.isEditable)
        #expect(view.sourceMode)
        let storage = try #require(view.diagramStorage)
        try verifySourceModeSingleSize(storage: storage)

        // 2. 编辑源码模式（!reading && sourceMode）
        try await mountAndWait(sourceMode: true, readOnlySource: false)
        #expect(view.isEditable)
        #expect(view.sourceMode)
        try verifySourceModeSingleSize(storage: storage)

        // 3. 切回实时预览模式（!reading && !sourceMode）：立即恢复比例字体与标题字阶，零缓存串染
        try await mountAndWait(sourceMode: false, readOnlySource: false)
        #expect(!view.sourceMode)
        let h1Range = ns.paragraphRange(for: NSRange(location: 0, length: 0))
        let h1Para = try #require(storage.textContentStorage(storage, textParagraphWith: h1Range))
        let h1Font = try #require(h1Para.attributedString.attribute(.font, at: 2, effectiveRange: nil) as? NSFont)
        #expect((h1Font.familyName ?? "").caseInsensitiveCompare("Baskerville") == .orderedSame)
        #expect(abs(h1Font.pointSize - fontSize * MacTypography.headingScale(level: 1)) < 0.05)

        let bodyLoc = ns.range(of: "Normal paragraph").location
        let bodyRange = ns.paragraphRange(for: NSRange(location: bodyLoc, length: 0))
        let bodyPara = try #require(storage.textContentStorage(storage, textParagraphWith: bodyRange))
        let bodyFont = try #require(bodyPara.attributedString.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect((bodyFont.familyName ?? "").caseInsensitiveCompare("Baskerville") == .orderedSame)
        #expect(abs(bodyFont.pointSize - fontSize) < 0.01)
    }

    @Test func a1PlainTextRoutesToReadOnlyNoteTextWhileMermaidStaysInReadingText() throws {
        let companionExtensions = ["notes.txt", "data.json", "config.yaml", "ci.yml", "settings.toml", "table.csv", "grid.tsv"]
        for file in companionExtensions {
            let kind = try #require(HortusFile.kind(for: file), "\(file) 应识别为 .plainText")
            #expect(kind == .plainText)
            #expect(EditorSurfacePolicy.usesReadOnlySource(isReading: true, fileKind: kind, sourceMode: false))
            #expect(!EditorSurfacePolicy.usesRenderedReadingView(isReading: true, fileKind: kind, sourceMode: false))
            #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: false, fileKind: kind, sourceMode: false))
        }

        let mmdKind = try #require(HortusFile.kind(for: "diagram.mmd"))
        #expect(mmdKind == .mermaid)
        #expect(EditorSurfacePolicy.usesRenderedReadingView(isReading: true, fileKind: mmdKind, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: true, fileKind: mmdKind, sourceMode: false))
        #expect(!EditorSurfacePolicy.usesReadOnlySource(isReading: true, fileKind: mmdKind, sourceMode: true))
    }

    @Test func a1InlineReadingSurfaceRendersCalloutEmptyCodeAndPropertiesInEmbedAndAgent() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let root = try Self.makeTempDir("hortus-160b-m1-inline-surface")
        defer { try? FileManager.default.removeItem(at: root) }
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)

        let richMarkdown = """
        ---
        status: active
        ---

        > [!NOTE] Important Callout
        > Body line inside callout.

        ```
        ```

        ```swift
        let greeting = "hello"
        ```
        """
        try richMarkdown.write(to: vault.appendingPathComponent("target.md"), atomically: true, encoding: .utf8)
        try "![[target]]\n".write(to: vault.appendingPathComponent("host.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: root.appendingPathComponent("config").path,
            cache: root.appendingPathComponent("cache").path
        )
        let handle = try core.openVault(path: vault.path)
        defer { handle.close() }
        let app = ApplicationWorkspace()
        app.core = core
        let record = app.initial
        app.configure(record)
        let context = VaultContext(handle: handle)
        app.contexts[context.root] = context
        await record.workspace.attach(context, state: nil)
        let indexDeadline = ContinuousClock.now + .seconds(5)
        while handle.linkCompletions(query: "target", limit: 5).isEmpty, ContinuousClock.now < indexDeadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        let service = DiagramService()
        let mathService = MathService()

        // 1. 内嵌笔记（EmbeddedReadingView）共享装配验证
        let embedReq = EmbedRequest(
            source: "host.md",
            target: "target",
            heading: nil,
            alias: nil,
            ancestors: ["host.md"],
            depth: 0,
            handle: handle,
            vault: vault.path,
            width: 560,
            size: 15,
            dark: false,
            service: service,
            mathService: mathService,
            knowledgeVersion: 1
        )
        let preparedEmbed = try #require(await EmbedRenderer.shared.prepare(embedReq))
        #expect(preparedEmbed.info.resolvedPath == "target.md")
        let embedView = EmbeddedReadingView(prepared: preparedEmbed, request: embedReq)
        embedView.start()
        defer { embedView.cancel() }
        let embedStyling = try #require(embedView.textView.sourceStyling)
        #expect(embedStyling.calloutBlocks.contains { $0.kind == .note })
        #expect(embedStyling.codeBlocks.contains { $0.isEmptyPlaceholder })
        #expect(embedStyling.codeBlocks.contains { !$0.isEmptyPlaceholder && $0.language == "swift" })
        #expect(embedView.textView.string.contains("Important Callout"))
        #expect(embedView.textView.string.contains("let greeting = \"hello\""))
        #expect(!embedView.textView.string.contains("\u{e000}"))

        // 2. Agent 完成态消息（AgentMarkdownContentView）共享装配验证
        let agentReq = AgentMarkdownRequest(
            segmentID: UUID(),
            markdown: richMarkdown,
            vaultRoot: vault.path,
            vault: handle,
            width: 340,
            fontSize: 13,
            bodyFont: nil,
            codeFont: nil,
            dark: false,
            increasedContrast: false,
            knowledgeVersion: 0,
            diagramService: service,
            mathService: mathService
        )
        let preparedAgent = try #require(await AgentMarkdownRenderer.shared.prepare(agentReq))
        let agentView = AgentMarkdownContentView()
        agentView.apply(
            prepared: preparedAgent,
            width: 340,
            diagramService: service,
            vault: handle,
            generation: 1
        )
        let agentStyling = try #require(agentView.textView.sourceStyling)
        #expect(agentStyling.calloutBlocks.contains { $0.kind == .note })
        #expect(agentStyling.codeBlocks.contains { $0.isEmptyPlaceholder })
        #expect(agentStyling.codeBlocks.contains { !$0.isEmptyPlaceholder && $0.language == "swift" })
        #expect(agentView.textView.string.contains("status: active"))
        #expect(!agentView.textView.string.contains("\u{e000}"))
        #expect(agentView.measuredHeight(forWidth: 340) > 40)
    }

    // MARK: - A1(2) Liquid Glass 无障碍回退、单一守卫、滚轮与色板审计（M2）

    @Test func a2SingleSettingsGuardGlassFallbacksScrollAndStaticTokenAudit() async throws {
        TestWindowSupport.ensureBackgroundHost()

        // 1. 设置窗仅存在唯一 ToolbarFocusGuard 实例（重复附加幂等）
        let settingsWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 480),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        settingsWindow.isReleasedWhenClosed = false
        settingsWindow.identifier = ToolbarFocusGuard.settingsIdentifier
        defer { settingsWindow.close() }
        let guard1 = ToolbarFocusGuard.attachSettingsGuard(to: settingsWindow, sweep: false)
        let guard2 = ToolbarFocusGuard.attachSettingsGuard(to: settingsWindow, sweep: true)
        #expect(guard1 === guard2)
        #expect(ToolbarFocusGuard.activeGuardCount(for: settingsWindow) == 1)

        // 2. SwiftUI 共享玻璃修饰器与 AppKit ChromeGlassFloatingBar / TableActionBar 无障碍回退
        let shape = RoundedRectangle(cornerRadius: ChromeMetrics.popoverRadius, style: .continuous)
        let defaultMod = ChromeGlassSurfaceModifier(
            shape: shape,
            increasedContrastOverride: false,
            reduceTransparencyOverride: false
        )
        let reducedMod = ChromeGlassSurfaceModifier(
            shape: shape,
            increasedContrastOverride: false,
            reduceTransparencyOverride: true
        )
        let highContrastMod = ChromeGlassSurfaceModifier(
            shape: shape,
            increasedContrastOverride: true,
            reduceTransparencyOverride: false
        )
        #expect(!defaultMod.usesOpaqueFallback)
        #expect(reducedMod.usesOpaqueFallback)
        #expect(highContrastMod.usesOpaqueFallback)

        defer {
            ChromeGlassFloatingBar.reduceTransparencyOverrideForTesting = nil
            ChromeGlassFloatingBar.increasedContrastOverrideForTesting = nil
        }
        let tableBar = TableActionBar()
        ChromeGlassFloatingBar.reduceTransparencyOverrideForTesting = false
        ChromeGlassFloatingBar.increasedContrastOverrideForTesting = false
        tableBar.updateSurfaceStyle()
        #expect(!tableBar.isUsingOpaqueFallback)
        #expect(!tableBar.glassView.isHidden)

        ChromeGlassFloatingBar.reduceTransparencyOverrideForTesting = true
        tableBar.updateSurfaceStyle()
        #expect(tableBar.isUsingOpaqueFallback)
        #expect(tableBar.glassView.isHidden)
        #expect((tableBar.layer?.borderWidth ?? 0) >= 1.0)

        ChromeGlassFloatingBar.reduceTransparencyOverrideForTesting = false
        ChromeGlassFloatingBar.increasedContrastOverrideForTesting = true
        tableBar.updateSurfaceStyle()
        #expect(tableBar.isUsingOpaqueFallback)
        #expect(tableBar.glassView.isHidden)
        #expect((tableBar.layer?.borderWidth ?? 0) >= 1.0)

        // 3. AgentPanelView 展开工具详情不嵌套竖向 ScrollView
        let agentPanelSource = try String(
            contentsOf: Self.sourcesRoot().appendingPathComponent("AgentPanelView.swift"),
            encoding: .utf8
        )
        if let traceRange = agentPanelSource.range(of: "private func traceDetailBlock(") {
            let tail = String(agentPanelSource[traceRange.lowerBound...])
            let endIdx = tail.range(of: "\n    private func ", range: tail.index(after: tail.startIndex)..<tail.endIndex)?.lowerBound
                ?? tail.range(of: "\n}\n", range: tail.index(after: tail.startIndex)..<tail.endIndex)?.lowerBound
                ?? tail.endIndex
            let codeLines = tail[..<endIdx]
                .split(separator: "\n")
                .filter { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("//") }
                .joined(separator: "\n")
            #expect(!codeLines.contains("ScrollView"), "traceDetailBlock 不应嵌套竖向 ScrollView")
        } else {
            Issue.record("未找到 AgentPanelView.traceDetailBlock")
        }

        // 4. DiagramFocus.FocusCanvasView 外观切换重排 + 离散滚轮步长大于精细单像素 + 复用共享 DiagramService
        let focusTemp = try Self.makeTempDir("hortus-160b-m2-focus")
        defer { try? FileManager.default.removeItem(at: focusTemp) }
        let focusVault = focusTemp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: focusVault, withIntermediateDirectories: true)
        let mmdURL = focusVault.appendingPathComponent("graph.mmd")
        try "flowchart LR\n  A[Start] --> B[End]\n".write(to: mmdURL, atomically: true, encoding: .utf8)
        let focusCore = try WorkspaceCore.inDirectories(
            config: focusTemp.appendingPathComponent("config").path,
            cache: focusTemp.appendingPathComponent("cache").path
        )
        let focusDocSession = try focusCore.openDocument(vault: focusVault.path, path: "graph.mmd")
        let focusDoc = NoteDocument(io: DocumentIO(session: focusDocSession, url: mmdURL), initial: try focusDocSession.initial())
        defer { focusDoc.stopForShutdown() }
        let sharedService = DiagramService()
        let focusSession = DiagramFocusSession(
            note: "graph.mmd",
            vault: focusVault.path,
            ordinal: 1,
            document: focusDoc,
            reading: true,
            selection: NSRange(location: 0, length: 0),
            scroll: .zero,
            initial: nil
        )
        let canvas = FocusCanvasView(
            session: focusSession,
            core: focusCore,
            service: sharedService,
            fontSize: 15
        )
        let hostWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 420),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        hostWindow.isReleasedWhenClosed = false
        defer { hostWindow.close() }
        canvas.frame = NSRect(x: 0, y: 0, width: 640, height: 420)
        hostWindow.contentView = canvas
        hostWindow.appearance = NSAppearance(named: .aqua)
        canvas.reload()
        let focusDeadline = ContinuousClock.now + .seconds(5)
        while !canvas.inspectionReady, ContinuousClock.now < focusDeadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        try #require(canvas.inspectionReady)
        let beforeReloads = canvas.rustLayoutCalls
        hostWindow.appearance = NSAppearance(named: .darkAqua)
        canvas.viewDidChangeEffectiveAppearance()
        let darkDeadline = ContinuousClock.now + .seconds(5)
        while canvas.rustLayoutCalls <= beforeReloads, ContinuousClock.now < darkDeadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(canvas.rustLayoutCalls > beforeReloads)

        // 离散滚轮 vs 精细触控板单像素位移对比
        let discreteCG = try #require(CGEvent(
            scrollWheelEvent2Source: nil,
            units: .line,
            wheelCount: 2,
            wheel1: 1,
            wheel2: 0,
            wheel3: 0
        ))
        let preciseCG = try #require(CGEvent(
            scrollWheelEvent2Source: nil,
            units: .pixel,
            wheelCount: 2,
            wheel1: 1,
            wheel2: 0,
            wheel3: 0
        ))
        let discreteEvent = try #require(NSEvent(cgEvent: discreteCG))
        let preciseEvent = try #require(NSEvent(cgEvent: preciseCG))
        let discretePan = FocusCanvasView.panDelta(for: discreteEvent)
        let precisePan = FocusCanvasView.panDelta(for: preciseEvent)
        #expect(abs(discretePan.y) > abs(precisePan.y))

        // 5. 静态审计：非令牌生产文件零硬编码 RGB/sRGB 色值、零 NSVisualEffectView 残留
        let sourcesDir = Self.sourcesRoot()
        let items = try FileManager.default.contentsOfDirectory(at: sourcesDir, includingPropertiesForKeys: nil)
        let colorRegex = try Regex(#"\b(?:Color|NSColor)\s*\(\s*(?:red|srgbRed|calibratedRed|displayP3Red):"#)
        let vevRegex = try Regex(#"\bNSVisualEffectView\b"#)
        var colorHits: [String] = []
        var vevHits: [String] = []
        for url in items where url.pathExtension == "swift" {
            let name = url.lastPathComponent
            if name == "ChromeAesthetics.swift" || name == "ContentAesthetics.swift" { continue }
            let text = try String(contentsOf: url, encoding: .utf8)
            if text.contains(colorRegex) { colorHits.append(name) }
            if text.contains(vevRegex) { vevHits.append(name) }
        }
        #expect(colorHits.isEmpty, "非令牌文件仍存在硬编码色值：\(colorHits)")
        #expect(vevHits.isEmpty, "生产文件仍存在 NSVisualEffectView 残留：\(vevHits)")
    }

    // MARK: - A1(3) 5 MB 热路径、稀疏偏移、共享媒体监听与生命周期/权限卫生（M3）

    @Test func a3BoundedContextWindow5MBFormatAndLinkCompletionAccuracy() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let root = try Self.makeTempDir("hortus-160b-m3-5mb")
        defer { try? FileManager.default.removeItem(at: root) }
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)

        try "# Target Note\n\nBody.\n".write(to: vault.appendingPathComponent("Target.md"), atomically: true, encoding: .utf8)

        // 构造 ~5.1 MB 文档：中段同时包含围栏代码块与正常粗体/双链段落
        let fillerLine = String(repeating: "alpha beta gamma delta epsilon zeta eta theta iota kappa ", count: 4) + "\n"
        let halfBlock = String(repeating: fillerLine, count: 11_000) // ~2.5 MB
        let middleSection = """

        ```swift
        let codeVar = "[[Tar"
        ```

        Normal prose with **boldword** and [[Tar

        """
        let hugeText = halfBlock + middleSection + halfBlock
        try #require(hugeText.utf8.count > 5_000_000)
        let hugeURL = vault.appendingPathComponent("huge.md")
        try hugeText.write(to: hugeURL, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: root.appendingPathComponent("config").path,
            cache: root.appendingPathComponent("cache").path
        )
        let handle = try core.openVault(path: vault.path)
        defer { handle.close() }
        let app = ApplicationWorkspace()
        app.core = core
        let record = app.initial
        app.configure(record)
        let context = VaultContext(handle: handle)
        app.contexts[context.root] = context
        await record.workspace.attach(context, state: nil)
        // 等待后台扫描与双链索引就绪
        let indexDeadline = ContinuousClock.now + .seconds(10)
        while handle.linkCompletions(query: "Tar", limit: 5).isEmpty, ContinuousClock.now < indexDeadline {
            try await Task.sleep(for: .milliseconds(25))
        }
        try #require(!handle.linkCompletions(query: "Tar", limit: 5).isEmpty)

        let ns = hugeText as NSString
        let fenceRange = ns.range(of: "```swift\nlet codeVar = \"[[Tar\"\n```")
        let codeCaret = ns.range(of: "codeVar").location
        let codeLinkStart = ns.range(of: "[[Tar", range: fenceRange).location
        let boldWordLoc = ns.range(of: "boldword").location
        let proseLinkStart = ns.range(of: "[[Tar", options: .backwards).location
        try #require(fenceRange.location != NSNotFound && codeCaret != NSNotFound && boldWordLoc != NSNotFound && proseLinkStart != NSNotFound)

        let styling = SourceStyling()
        styling.installReading(
            [SourceStyleRun(start: UInt64(fenceRange.location), length: UInt64(fenceRange.length), mask: SourceStyleMask.fencedCode.rawValue)],
            size: 15
        )
        styling.rebuildEditingCodeBlocks(in: ns)

        // 1. 围栏代码块内：有界窗口 < 32 KB，formatContext 为 codeBlock == true，linkCompletionsAt 返回空
        let codeWindow = BoundedMarkdownContextWindow.extract(
            from: ns,
            targetRange: NSRange(location: codeCaret, length: 0),
            styling: styling,
            editingTypography: EditingTypography()
        )
        #expect(codeWindow.usedBoundedWindow)
        #expect(codeWindow.text.utf16.count < 32 * 1024)
        let codeFormat = markdownFormatContext(
            text: codeWindow.text,
            selectionStart: UInt64(codeWindow.localRange.location),
            selectionEnd: UInt64(NSMaxRange(codeWindow.localRange))
        )
        #expect(codeFormat.codeBlock)
        #expect(codeFormat.formattingDisabled)

        let codeLinkWindow = BoundedMarkdownContextWindow.extract(
            from: ns,
            targetRange: NSRange(location: codeLinkStart, length: 5),
            styling: styling,
            editingTypography: EditingTypography()
        )
        #expect(codeLinkWindow.text.utf16.count < 32 * 1024)
        let codeCandidate = NSMutableString(string: codeLinkWindow.text)
        codeCandidate.insert("]]", at: NSMaxRange(codeLinkWindow.localRange))
        let codeHits = handle.linkCompletionsAt(
            text: codeCandidate as String,
            linkStart: UInt64(codeLinkWindow.localRange.location),
            query: "Tar",
            limit: 7
        )
        #expect(codeHits.isEmpty)

        // 2. 正常段落内：有界窗口 < 32 KB，formatContext 为 bold == true && !codeBlock，linkCompletionsAt 命中 Target
        let proseWindow = BoundedMarkdownContextWindow.extract(
            from: ns,
            targetRange: NSRange(location: boldWordLoc + 2, length: 0),
            styling: styling,
            editingTypography: EditingTypography()
        )
        #expect(proseWindow.usedBoundedWindow)
        #expect(proseWindow.text.utf16.count < 32 * 1024)
        let proseFormat = markdownFormatContext(
            text: proseWindow.text,
            selectionStart: UInt64(proseWindow.localRange.location),
            selectionEnd: UInt64(NSMaxRange(proseWindow.localRange))
        )
        #expect(proseFormat.bold)
        #expect(!proseFormat.codeBlock)

        let proseLinkWindow = BoundedMarkdownContextWindow.extract(
            from: ns,
            targetRange: NSRange(location: proseLinkStart, length: 5),
            styling: styling,
            editingTypography: EditingTypography()
        )
        #expect(proseLinkWindow.text.utf16.count < 32 * 1024)
        let proseCandidate = NSMutableString(string: proseLinkWindow.text)
        proseCandidate.insert("]]", at: NSMaxRange(proseLinkWindow.localRange))
        let proseHits = handle.linkCompletionsAt(
            text: proseCandidate as String,
            linkStart: UInt64(proseLinkWindow.localRange.location),
            query: "Tar",
            limit: 7
        )
        #expect(proseHits.contains { $0.path == "Target.md" })

        // 3. 真实 DiagramTextView.scheduleFormatContextRefresh 与 LinkCompletion.update 端到端窗口长度验证
        let session = try core.openDocument(vault: vault.path, path: "huge.md")
        let hugeDoc = NoteDocument(io: DocumentIO(session: session, url: hugeURL), initial: try session.initial())
        defer { hugeDoc.stopForShutdown() }

        let editorWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 720, height: 480),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        editorWindow.isReleasedWhenClosed = false
        defer { editorWindow.close() }
        let editorView = DiagramTextView(diagramLayout: true)
        editorView.isReading = false
        editorView.isEditable = true
        editorView.isSelectable = true
        editorView.representedPath = "huge.md"
        editorView.representedDocument = ObjectIdentifier(hugeDoc)
        editorView.sourceStyling = styling
        editorView.textStorage?.setAttributedString(NSAttributedString(string: hugeText))
        editorView.sourceUTF16Length = ns.length
        editorView.frame = NSRect(x: 0, y: 0, width: 720, height: 480)
        editorWindow.contentView = editorView
        let coord = NoteText.EditorCoordinator()
        coord.view = editorView
        coord.setDocumentForFormatContextTesting(hugeDoc)
        editorView.editingCoordinator = coord
        TestWindowSupport.present(editorWindow, firstResponder: editorView)

        // 移动光标至 5 MB 中段粗体词并触发 scheduleFormatContextRefresh
        let beforeQueries = coord.formatContextQueryCount
        editorView.setSelectedRange(NSRange(location: boldWordLoc + 2, length: 0))
        coord.scheduleFormatContextRefresh(immediate: true)
        let fmtDeadline1 = ContinuousClock.now + .seconds(5)
        while (coord.formatContextQueryCount <= beforeQueries || !hugeDoc.formatToolbarState.context.bold),
              ContinuousClock.now < fmtDeadline1 {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(coord.lastFormatContextWindowUTF16Length > 0)
        #expect(coord.lastFormatContextWindowUTF16Length < 32 * 1024)
        #expect(hugeDoc.formatToolbarState.context.bold)
        #expect(!hugeDoc.formatToolbarState.context.codeBlock)

        // 移动光标至 5 MB 中段围栏代码块内并触发 scheduleFormatContextRefresh
        let beforeCodeQueries = coord.formatContextQueryCount
        editorView.setSelectedRange(NSRange(location: codeCaret, length: 0))
        coord.scheduleFormatContextRefresh(immediate: true)
        let fmtDeadline2 = ContinuousClock.now + .seconds(5)
        while (coord.formatContextQueryCount <= beforeCodeQueries || !hugeDoc.formatToolbarState.context.codeBlock),
              ContinuousClock.now < fmtDeadline2 {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(coord.lastFormatContextWindowUTF16Length > 0)
        #expect(coord.lastFormatContextWindowUTF16Length < 32 * 1024)
        #expect(hugeDoc.formatToolbarState.context.codeBlock)

        // 移动光标至 5 MB 中段正文 `[[Tar` 末尾并触发真实 LinkCompletion.update
        editorView.setSelectedRange(NSRange(location: proseLinkStart + 5, length: 0))
        editorView.linkCompletion.update(view: editorView, handle: handle, edited: true)
        let linkDeadline = ContinuousClock.now + .seconds(5)
        while editorView.linkCompletion.results.isEmpty, ContinuousClock.now < linkDeadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(editorView.linkCompletion.lastCompletionWindowUTF16Length > 0)
        #expect(editorView.linkCompletion.lastCompletionWindowUTF16Length < 32 * 1024)
        #expect(editorView.linkCompletion.results.contains { $0.path == "Target.md" })
        editorView.linkCompletion.close()
        coord.detach()
    }

    @Test func a3SparseDiagramSourceOffsets5_3MBMemoryAndExactBidirectionalMapping() throws {
        // 构造 ~5.3 MB 含 ASCII / 中文 / 4 字节 Emoji 代理对的多行文本
        let lineChunk = "Line 标题 🚀 alpha beta gamma delta 0123456789 中文测试段\n"
        let repeatCount = 5_350_000 / lineChunk.utf8.count
        let source = String(repeating: lineChunk, count: repeatCount)
        try #require(source.utf8.count >= 5_300_000)

        let offsets = DiagramSourceOffsets(source)
        #expect(offsets.indexMemoryBytes < 256 * 1024, "5.3 MB 索引占用应 < 256 KB，实测 \(offsets.indexMemoryBytes) B")
        #expect(offsets.utf8Count == source.utf8.count)
        #expect(offsets.utf16Count == (source as NSString).length)

        // 校验首行、中段、末尾三处 UTF-8 <-> UTF-16 与行列双向精确映射
        let chunkUtf8 = lineChunk.utf8.count
        let chunkUtf16 = (lineChunk as NSString).length
        let sampleLines = [0, repeatCount / 2, repeatCount - 1]
        for lineIdx in sampleLines {
            let expectedUtf8 = lineIdx * chunkUtf8
            let expectedUtf16 = lineIdx * chunkUtf16
            #expect(offsets.utf16Offset(forUtf8: expectedUtf8) == expectedUtf16)
            #expect(offsets.utf8Offset(forUtf16: expectedUtf16) == expectedUtf8)
            let lc = try #require(offsets.lineAndUTF16Column(forUtf8: expectedUtf8))
            #expect(lc.line == lineIdx && lc.column == 0)
            let back = try #require(offsets.offsets(forLine: lineIdx, utf16Column: 0))
            #expect(back.utf8 == expectedUtf8 && back.utf16 == expectedUtf16)

            // 校验行内 4 字节 Emoji "🚀" 边界与多字节中间拒绝
            let emojiPrefix = "Line 标题 "
            let emojiUtf8 = expectedUtf8 + emojiPrefix.utf8.count
            let emojiUtf16 = expectedUtf16 + (emojiPrefix as NSString).length
            #expect(offsets.range(start: UInt64(emojiUtf8), end: UInt64(emojiUtf8 + 4)) == NSRange(location: emojiUtf16, length: 2))
            #expect(offsets.range(start: UInt64(emojiUtf8 + 1), end: UInt64(emojiUtf8 + 4)) == nil)
            #expect(offsets.utf8Offset(forUtf16: emojiUtf16 + 1) == nil)
            let emojiLC = try #require(offsets.lineAndUTF16Column(forUtf16: emojiUtf16))
            #expect(emojiLC.line == lineIdx && emojiLC.column == (emojiPrefix as NSString).length)
        }
    }

    @Test func a3SharedMediaDirectoryWatcherOffscreenImageReleaseTeardownAndProbePermissions() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let root = try Self.makeTempDir("hortus-160b-m3-media")
        defer { try? FileManager.default.removeItem(at: root) }
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        let imgDir = vault.appendingPathComponent("assets", isDirectory: true)
        try FileManager.default.createDirectory(at: imgDir, withIntermediateDirectories: true)

        var views: [MediaView] = []
        for idx in 1...4 {
            let fileURL = imgDir.appendingPathComponent("pic-\(idx).png")
            try Self.writePNG(to: fileURL)
            let block = MediaBlock(
                blockId: UInt64(idx),
                sourceStart: 0,
                sourceLength: 10,
                displayStart: 0,
                displayLength: 1,
                columns: [],
                minimumColumn: 0,
                alignments: Data(),
                cells: [],
                rows: 0,
                imageTarget: "assets/pic-\(idx).png",
                imageAlt: "pic \(idx)",
                imagePath: fileURL.path,
                imageReason: "",
                imageWiki: false,
                imageWidth: nil
            )
            let prepared = PreparedMedia(block: block, imageSize: CGSize(width: 32, height: 24), reason: "", version: "v1")
            let media = MediaView(prepared, width: 320, size: 15, vault: vault.path)
            views.append(media)
        }
        defer { views.forEach { $0.detach() } }

        // 1. onRefresh == nil 时不注册监听器
        #expect(MediaFileWatchHub.shared.activeSourceCount(for: imgDir.path) == 0)

        // 2. 4 张同目录 MediaView 均开启 refresh 时，共享唯一 1 个目录 DispatchSource
        for media in views {
            media.onRefresh = {}
        }
        #expect(MediaFileWatchHub.shared.activeSourceCount(for: imgDir.path) == 1)
        #expect(MediaFileWatchHub.shared.activeSubscriberCount(for: imgDir.path) == 4)

        // 3. 可见解码后离屏隐藏立即释放视图强持 CGImage（LocalImageCache 仍保留真 LRU 像素）
        let first = views[0]
        first.isHidden = false
        first.becameVisible()
        let decodeDeadline = ContinuousClock.now + .seconds(3)
        while !first.hasDecodedImage, ContinuousClock.now < decodeDeadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(first.hasDecodedImage)
        first.isHidden = true
        #expect(!first.hasDecodedImage)

        // 全部 detach 后目录监听清零
        for media in views { media.detach() }
        #expect(MediaFileWatchHub.shared.activeSourceCount(for: imgDir.path) == 0)

        // 4. 删除当前 Agent 会话后全部 7 个在途后台任务均已取消
        let agentModel = AgentPanelModel()
        agentModel.seedBackgroundTasksForDeletionTeardownTesting(sessionID: "sess-160b-del")
        #expect(agentModel.inspectionActiveBackgroundTaskCount == 7)
        agentModel.resetDisplayedSessionAfterDeletion(deletedIDs: ["sess-160b-del"])
        #expect(agentModel.inspectionActiveBackgroundTaskCount == 0)
        #expect(agentModel.currentSessionID == nil)

        // 5. LoginShellEnvironment 临时探测文件权限严格为 0o600
        let probe = try #require(LoginShellEnvironment.createPrivateProbeFile(in: root))
        defer {
            try? probe.handle.close()
            try? FileManager.default.removeItem(at: probe.url)
        }
        let attrs = try FileManager.default.attributesOfItem(atPath: probe.url.path)
        let posix = try #require((attrs[.posixPermissions] as? NSNumber)?.intValue)
        #expect(posix == 0o600, "探测临时文件权限应为 0o600，实测 \(String(posix, radix: 8))")
    }

    // MARK: - A1(4) Inspection 编译拓扑隔离（M4）

    @Test func a4InspectionTopologyIsolationVerified() throws {
        let sourcesDir = Self.sourcesRoot()
        let topLevelFiles = try FileManager.default.contentsOfDirectory(at: sourcesDir, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "swift" }
            .map(\.lastPathComponent)
            .sorted()

        let topLevelInspectionFiles = topLevelFiles.filter { $0.contains("Inspection") }
        #expect(
            topLevelInspectionFiles == ["InspectionWindowPolicy.swift"],
            "Sources/Hortus/ 顶层应仅余 InspectionWindowPolicy.swift，实测 \(topLevelInspectionFiles)"
        )

        let inspectionDir = sourcesDir.appendingPathComponent("Inspection", isDirectory: true)
        let cliInspectionFiles = try FileManager.default.contentsOfDirectory(at: inspectionDir, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "swift" }
            .map(\.lastPathComponent)
            .sorted()
        #expect(cliInspectionFiles.count >= 15)
        #expect(cliInspectionFiles.contains("ReadingInspection.swift"))
        #expect(cliInspectionFiles.contains("EditingInspection.swift"))
        #expect(cliInspectionFiles.contains("WorkspaceInspection.swift"))

        let testsDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        #expect(FileManager.default.fileExists(atPath: testsDir.appendingPathComponent("M33aInspection.swift").path))
        #expect(FileManager.default.fileExists(atPath: testsDir.appendingPathComponent("M33bInspection.swift").path))
        #expect(FileManager.default.fileExists(atPath: testsDir.appendingPathComponent("InspectionTestSupport.swift").path))

        let packageSwift = try String(
            contentsOf: Self.macosPackageRoot().appendingPathComponent("Package.swift"),
            encoding: .utf8
        )
        #expect(packageSwift.contains("HORTUS_DEBUG_INSPECTION"))
        #expect(packageSwift.contains(#"exclude: enableDebugInspection ? [] : ["Inspection"]"#))

        // 生产 VaultSplitViewController 不再反向引用 M33aInspection / M33bInspection
        let splitSource = try String(
            contentsOf: sourcesDir.appendingPathComponent("VaultSplitViewController.swift"),
            encoding: .utf8
        )
        #expect(!splitSource.contains("M33aInspection"))
        #expect(!splitSource.contains("M33bInspection"))
    }
}
