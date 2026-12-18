import AppKit
import Darwin
import Foundation
import HortusApple
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite("M27b macOS Agent Rendering, Context Chips & Editor Insertion", .serialized) @MainActor
struct M27bAgentRenderingTests {

    private final class MockFactory: AgentRuntimeFactory, @unchecked Sendable {
        private let runtime: AgentRuntimeHandle

        init(scriptJSON: String) throws {
            self.runtime = try AgentRuntimeHandle.newMock(scriptJson: scriptJSON)
        }

        var handle: AgentRuntimeHandle { runtime }

        func makeRuntime() throws -> AgentRuntimeHandle {
            runtime
        }
    }

    @MainActor
    private final class Fixture {
        let directory: URL
        let vault: URL
        let dataDir: URL
        let configDir: URL
        let cacheDir: URL
        let core: WorkspaceCore
        let defaultsSuiteName: String
        let userDefaults: UserDefaults
        private let previousDataDir: String?

        init() throws {
            _ = NSApplication.shared
            defaultsSuiteName = "app.hortus.tests.m27b.\(UUID().uuidString)"
            guard let defaults = UserDefaults(suiteName: defaultsSuiteName) else {
                throw CocoaError(.fileNoSuchFile)
            }
            defaults.removePersistentDomain(forName: defaultsSuiteName)
            userDefaults = defaults
            directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("hortus-m27b-\(UUID().uuidString)", isDirectory: true)
            vault = directory.appendingPathComponent("vault", isDirectory: true)
            dataDir = directory.appendingPathComponent("data", isDirectory: true)
            configDir = directory.appendingPathComponent("config", isDirectory: true)
            cacheDir = directory.appendingPathComponent("cache", isDirectory: true)
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: vault.appendingPathComponent("guide"), withIntermediateDirectories: true)

            try "# Target\n\nLinked target note.\n".write(
                to: vault.appendingPathComponent("Target.md"),
                atomically: true,
                encoding: .utf8
            )
            try """
            # Architecture

            First paragraph line.
            Second paragraph line.
            Third paragraph line.

            | Key | Value |
            | --- | --- |
            | Mode | Native |
            | Cache | Bounded |

            Tail line.
            """.write(
                to: vault.appendingPathComponent("guide/Architecture.md"),
                atomically: true,
                encoding: .utf8
            )
            try "flowchart LR\n  A[Start] --> B[End]\n".write(
                to: vault.appendingPathComponent("diagram.mmd"),
                atomically: true,
                encoding: .utf8
            )

            previousDataDir = ProcessInfo.processInfo.environment["HORTUS_DATA_DIR"]
            setenv("HORTUS_DATA_DIR", dataDir.path, 1)
            core = try WorkspaceCore.inDirectories(config: configDir.path, cache: cacheDir.path)
        }

        func makeWorkspace(
            profiles: [StructuredAgentProfileInfo] = []
        ) async throws -> (ApplicationWorkspace, Workspace, VaultContext) {
            let application = ApplicationWorkspace(userDefaults: userDefaults)
            application.core = core
            await application.bootstrapCoreIfNeeded(core: core)
            if !profiles.isEmpty {
                application.applyAgentProfiles(profiles, defaultProfile: profiles.first?.id)
            }
            let handle = try core.openVault(path: vault.path)
            handle.updateSearchIndex(
                upserted: ["Target.md", "guide/Architecture.md", "diagram.mmd"],
                removed: []
            )
            let context = VaultContext(handle: handle)
            application.contexts[context.root] = context
            let workspace = application.initial.workspace
            await workspace.attach(context, state: nil)
            workspace.agentPanel.hortusCLIOverride = .forced(nil)
            workspace.agentPanel.loginPathOverride = ""
            return (application, workspace, context)
        }

        func snapshotFiles(under root: URL) -> [String] {
            var out: [String] = []
            let fm = FileManager.default
            guard let enumerator = fm.enumerator(at: root, includingPropertiesForKeys: nil) else {
                return out
            }
            for case let url as URL in enumerator {
                let rel = url.path.replacingOccurrences(of: root.path + "/", with: "")
                out.append(rel)
            }
            return out.sorted()
        }

        func shutdown(_ application: ApplicationWorkspace) async {
            await withCheckedContinuation { continuation in
                application.beginShutdownCleanup { continuation.resume() }
            }
        }

        func cleanup() {
            if let previousDataDir {
                setenv("HORTUS_DATA_DIR", previousDataDir, 1)
            } else {
                unsetenv("HORTUS_DATA_DIR")
            }
            userDefaults.removePersistentDomain(forName: defaultsSuiteName)
            try? FileManager.default.removeItem(at: directory)
        }
    }

    private static let repoRoot = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()

    private static func katexMathService() -> MathService {
        MathService(resourceDirectory: repoRoot.appendingPathComponent("apps/macos/Resources/Fonts/KaTeX"))
    }

    private func structuredProfile(id: String = "acp-demo") -> StructuredAgentProfileInfo {
        StructuredAgentProfileInfo(
            id: id,
            name: "Antigravity CLI",
            command: "agy",
            args: ["acp", "--stdio"],
            adapter: "acp",
            homeMode: "native",
            env: [:],
            envUnset: [],
            proxyMode: nil,
            proxyUrl: nil,
            proxyProfile: nil
        )
    }

    private func waitUntil(
        timeoutSeconds: Double = 6.0,
        condition: @MainActor () -> Bool
    ) async -> Bool {
        let deadline = ContinuousClock.now + .seconds(timeoutSeconds)
        while ContinuousClock.now < deadline {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(15))
        }
        return condition()
    }

    private func makeOffscreenWindow(width: CGFloat = 760, height: CGFloat = 560) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: height),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        return window
    }

    /// 挂载真实 `ReadingText` / `NoteText` 宿主视图，让 `document.mountedTextView` 真实就绪并跟随 `document.reading` 切换。
    private struct DocumentSurfaceHost: View {
        @Bindable var workspace: Workspace
        @Bindable var document: NoteDocument
        let path: String

        var body: some View {
            if document.reading {
                ReadingText(
                    document: document,
                    path: path,
                    vault: workspace.root ?? "",
                    fontSize: workspace.fontSize,
                    service: workspace.diagrams,
                    core: workspace.core,
                    openSource: { _, _ in },
                    remember: { _, _ in },
                    knowledgeHandle: workspace.context?.handle,
                    knowledgeVersion: workspace.context?.knowledgeVersion ?? 0,
                    bodyFont: workspace.bodyFont,
                    codeFont: workspace.codeFont
                )
            } else {
                NoteText(
                    text: document.text,
                    path: path,
                    vault: workspace.root ?? "",
                    fontSize: workspace.fontSize,
                    service: workspace.diagrams,
                    core: workspace.core,
                    document: document,
                    sourceMode: document.sourceMode,
                    remember: { _, _ in },
                    knowledgeHandle: workspace.context?.handle,
                    knowledgeVersion: workspace.context?.knowledgeVersion ?? 0,
                    bodyFont: workspace.bodyFont,
                    codeFont: workspace.codeFont
                )
            }
        }
    }

    // MARK: - A1: Pure in-memory rich rendering, streaming->sealing, links/tags/external & zero disk writes

    @Test func inMemoryRichRenderingStreamingSealingLinksTagsExternalAndZeroDiskWrites() async throws {
        await AgentMarkdownRenderer.shared.clearCache()
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (application, workspace, context) = try await fixture.makeWorkspace(profiles: [structuredProfile()])

        let vaultFilesBefore = fixture.snapshotFiles(under: fixture.vault)
        let cacheFilesBefore = fixture.snapshotFiles(under: fixture.cacheDir)

        // 1) 流式状态机：TextDelta 期间 isStreaming == true，思考/工具/完成触发 sealActiveTextSegment() 置为 false。
        let streamScript = #"""
        {
          "rules": [
            {
              "method": "initialize",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1 } }
            },
            {
              "method": "session/new",
              "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-stream-1" } }
            },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-stream-1",
                    "update": {
                      "sessionUpdate": "agent_message_chunk",
                      "content": { "type": "text", "text": "```swift\nlet partial = 1" }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "method": "session/request_permission",
                  "id": 91,
                  "params": {
                    "sessionId": "acp-stream-1",
                    "toolCall": { "title": "confirm_step" },
                    "options": [
                      { "optionId": "allow_once", "name": "Allow Once", "kind": "allow_once" },
                      { "optionId": "reject_once", "name": "Deny", "kind": "reject_once" }
                    ]
                  }
                }
              ]
            },
            {
              "response_id": 91,
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-stream-1",
                    "update": {
                      "sessionUpdate": "agent_message_chunk",
                      "content": { "type": "text", "text": "## Final\n\nAll done." }
                    }
                  }
                },
                {
                  "jsonrpc": "2.0",
                  "id": "$method_id:session/prompt",
                  "result": { "stopReason": "end_turn" }
                }
              ]
            }
          ]
        }
        """#
        let panel = workspace.agentPanel
        let factory = try MockFactory(scriptJSON: streamScript)
        panel.runtimeFactory = factory
        panel.submitPrompt("Stream test")

        let pausedAtApproval = await waitUntil {
            panel.phase == .awaitingApproval && panel.timeline.count >= 3
        }
        #expect(pausedAtApproval)
        // approvalRequested 封口了前序未闭合代码块正文段，isStreaming 必须为 false。
        if case let .assistant(preface) = panel.timeline[1] {
            #expect(preface.text.contains("let partial = 1"))
            #expect(!preface.isStreaming)
        } else {
            Issue.record("Expected assistant preface at index 1")
        }
        if case let .approval(approval) = panel.timeline[2], let allow = approval.allowControl {
            panel.decideApproval(approvalId: approval.approvalId, decision: allow.decision)
        }
        let finishedStream = await waitUntil { panel.phase == .ready }
        #expect(finishedStream)
        for item in panel.timeline {
            if case let .assistant(seg) = item {
                #expect(!seg.isStreaming)
            }
        }

        // 2) 全要素富文本（带库）：标题、列表、代码块、行内/块级公式、表格、Mermaid（含失败回退）、双链、断链、标签、外链。
        let richMarkdown = """
        ## Summary

        - Open [[Target]] or [[MissingNote]] with #demo-tag
        - Docs [Hortus](https://example.org/hortus), mail [Team](mailto:team@example.org), bad [XSS](javascript:alert(1))
        - Inline math $E = mc^2$

        ```swift
        func answer() -> Int {
            return 42
        }
        ```

        $$
        \\int_0^1 x^2 \\, dx = \\frac{1}{3}
        $$

        | Metric | Value |
        | --- | ---: |
        | Speed | 12 ms |

        ```mermaid
        flowchart LR
          A[Start] --> B[Finish]
        ```

        ```mermaid
        not_a_valid_diagram_syntax ::: ???
        ```
        """

        let mathService = Self.katexMathService()
        let segmentID = UUID()
        let request = AgentMarkdownRequest(
            segmentID: segmentID,
            markdown: richMarkdown,
            vaultRoot: fixture.vault.path,
            vault: context.handle,
            width: 320,
            fontSize: AgentMarkdownTypography.sidebarFontSize(workspaceFontSize: 15.0),
            bodyFont: nil,
            codeFont: nil,
            dark: false,
            increasedContrast: false,
            knowledgeVersion: context.knowledgeVersion,
            diagramService: workspace.diagrams,
            mathService: mathService
        )
        let prepared = try #require(await AgentMarkdownRenderer.shared.prepare(request))
        #expect(prepared.info.blocks.count >= 4)
        #expect(prepared.media.contains { !$0.block.columns.isEmpty })
        #expect(prepared.math.count == 2)
        #expect(prepared.math.allSatisfy { $0.math != nil })
        #expect(prepared.diagrams.count == 2)
        #expect(prepared.diagrams[0].prepared != nil)

        let window = makeOffscreenWindow(width: 400, height: 600)
        let contentView = AgentMarkdownContentView(frame: CGRect(x: 0, y: 0, width: 320, height: 40))
        window.contentView?.addSubview(contentView)

        var openedLinks: [(String, String?)] = []
        var openedTags: [String] = []
        var messages: [String] = []
        var externalURLs: [URL] = []
        contentView.onOpenResolvedLink = { path, heading in
            openedLinks.append((path, heading))
            workspace.openResolvedLink(path: path, heading: heading)
        }
        contentView.onShowTag = { tag in
            openedTags.append(tag)
            workspace.showTag(tag)
        }
        contentView.onShowMessage = { msg in
            messages.append(msg)
            workspace.showKnowledgeMessage(msg)
        }
        contentView.onOpenExternalURL = { url in
            externalURLs.append(url)
        }

        contentView.apply(
            prepared: prepared,
            width: 320,
            diagramService: workspace.diagrams,
            vault: context.handle,
            generation: 1
        )
        let measured = contentView.measuredHeight(forWidth: 320)
        #expect(measured > 140)
        contentView.frame = CGRect(x: 0, y: 0, width: 320, height: measured)
        window.layoutIfNeeded()
        contentView.inspectionTextView.layoutSubtreeIfNeeded()

        // 验证原生零缩进与各原生子组件真实挂载
        let tv = contentView.inspectionTextView
        #expect(tv.isReading)
        #expect(tv.isEmbedded)
        #expect(!tv.isEditable)
        #expect(tv.isSelectable)
        #expect(!tv.drawsBackground)
        #expect(tv.textContainerInset == NSSize(width: 0, height: 2))
        #expect(contentView.inspectionCodeBlockCount == 1)
        #expect(contentView.inspectionStyling.codeBlocks.first?.language == "swift")
        #expect(!tv.codeCopyButtons.isEmpty)
        #expect(contentView.inspectionHasTable)
        #expect(contentView.inspectionMediaCount == 1)
        #expect(contentView.inspectionMathCount == 2)
        #expect(tv.mathViews.count == 1)
        #expect(tv.inlineMath.count == 1)
        #expect(contentView.inspectionDiagramCount == 1)
        // 无效 Mermaid 回退为源码块而不留空
        #expect(contentView.inspectionText.contains("not_a_valid_diagram_syntax"))

        // 验证双链、断链、标签、安全外链与不安全 scheme 拒绝
        let displayed = contentView.inspectionText as NSString
        let targetRange = displayed.range(of: "Target")
        #expect(targetRange.location != NSNotFound)
        #expect(contentView.activate(at: targetRange.location))
        #expect(openedLinks.first?.0 == "Target.md")
        #expect(workspace.selected == "Target.md")

        let brokenRange = displayed.range(of: "MissingNote")
        #expect(brokenRange.location != NSNotFound)
        #expect(contentView.activate(at: brokenRange.location))
        #expect(!messages.isEmpty)

        let tagRange = displayed.range(of: "demo-tag")
        #expect(tagRange.location != NSNotFound)
        #expect(contentView.activate(at: tagRange.location))
        #expect(openedTags == ["demo-tag"])
        #expect(workspace.selectedTag == "demo-tag")

        let docsRange = displayed.range(of: "Hortus")
        #expect(docsRange.location != NSNotFound)
        #expect(contentView.activate(at: docsRange.location))
        #expect(externalURLs.last?.absoluteString == "https://example.org/hortus")

        let mailRange = displayed.range(of: "Team")
        #expect(mailRange.location != NSNotFound)
        #expect(contentView.activate(at: mailRange.location))
        #expect(externalURLs.last?.absoluteString == "mailto:team@example.org")

        let badRange = displayed.range(of: "XSS")
        #expect(badRange.location != NSNotFound)
        let countBeforeBad = externalURLs.count
        #expect(!contentView.activate(at: badRange.location))
        #expect(externalURLs.count == countBeforeBad)

        #expect(AgentMarkdownLinks.validatedExternalURL("https://example.com/a(b)") != nil)
        #expect(AgentMarkdownLinks.validatedExternalURL("http://example.com") != nil)
        #expect(AgentMarkdownLinks.validatedExternalURL("mailto:hello@example.com") != nil)
        #expect(AgentMarkdownLinks.validatedExternalURL("javascript:alert(1)") == nil)
        #expect(AgentMarkdownLinks.validatedExternalURL("file:///etc/passwd") == nil)
        #expect(AgentMarkdownLinks.validatedExternalURL("data:text/html,hi") == nil)

        // 3) 无库（vault == nil）同样可渲染表格/公式/Mermaid，缺失图片优雅降级不崩。
        let noVaultMarkdown = """
        ![diagram](missing.png)

        | ColA | ColB |
        | --- | --- |
        | 1 | 2 |

        Inline $a^2 + b^2 = c^2$

        ```mermaid
        flowchart LR
          X --> Y
        ```
        """
        let noVaultReq = AgentMarkdownRequest(
            segmentID: UUID(),
            markdown: noVaultMarkdown,
            vaultRoot: nil,
            vault: nil,
            width: 260,
            fontSize: 13.0,
            bodyFont: nil,
            codeFont: nil,
            dark: true,
            increasedContrast: false,
            knowledgeVersion: 0,
            diagramService: workspace.diagrams,
            mathService: mathService
        )
        let noVaultPrepared = try #require(await AgentMarkdownRenderer.shared.prepare(noVaultReq))
        #expect(noVaultPrepared.media.count == 2)
        #expect(noVaultPrepared.media[0].reason == "image.missing")
        #expect(noVaultPrepared.media[1].block.columns.count == 2)
        #expect(noVaultPrepared.math.count == 1)
        #expect(noVaultPrepared.math[0].math != nil)
        #expect(noVaultPrepared.diagrams.first?.prepared != nil)

        let noVaultView = AgentMarkdownContentView(frame: CGRect(x: 0, y: 0, width: 260, height: 40))
        window.contentView?.addSubview(noVaultView)
        noVaultView.apply(
            prepared: noVaultPrepared,
            width: 260,
            diagramService: workspace.diagrams,
            vault: nil,
            generation: 1
        )
        #expect(noVaultView.inspectionHasTable)
        #expect(noVaultView.inspectionDiagramCount == 1)

        // 4) 全程零临时文件写入库内或缓存目录。
        #expect(fixture.snapshotFiles(under: fixture.vault) == vaultFilesBefore)
        #expect(fixture.snapshotFiles(under: fixture.cacheDir) == cacheFilesBefore)

        contentView.tearDown()
        noVaultView.tearDown()
        window.close()
        await fixture.shutdown(application)
    }

    // MARK: - A2: Theme, font, contrast & narrow-width hot reflow + bounded LRU cache

    @Test func themeFontContrastAndNarrowWidthHotReflowWithoutLayoutLoop() async throws {
        await AgentMarkdownRenderer.shared.clearCache()
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (application, workspace, context) = try await fixture.makeWorkspace(profiles: [structuredProfile()])

        let sampleMarkdown = """
        ## Layout Probe

        Paragraph with long_unbreakable_identifier_for_narrow_sidebar_wrapping and $x = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}$.

        ```rust
        fn compute_metrics(width: f64) -> f64 { width * 2.0 }
        ```

        | Column One | Column Two | Column Three | Column Four |
        | --- | --- | --- | --- |
        | Alpha value | Beta value | Gamma value | Delta value |

        ```mermaid
        flowchart LR
          Start[Input] --> Process[Render] --> Done[Output]
        ```
        """

        let window = makeOffscreenWindow(width: 480, height: 640)
        let view = AgentMarkdownContentView(frame: CGRect(x: 0, y: 0, width: 320, height: 40))
        window.contentView?.addSubview(view)

        var heightCallbacks = 0
        view.onHeightChange = { _, _ in
            heightCallbacks += 1
        }

        let configs: [(width: Double, size: Double, dark: Bool, contrast: Bool, bodyFont: String?, codeFont: String?)] = [
            (220, 13, false, false, nil, nil),
            (220, 13, true, false, nil, nil),
            (260, 15, true, true, "Helvetica Neue", "Menlo"),
            (420, 17, false, false, nil, "Menlo"),
            (220, 11, false, true, nil, nil),
        ]

        let mathService = Self.katexMathService()
        let segID = UUID()
        var generation: UInt64 = 0
        for cfg in configs {
            generation += 1
            let req = AgentMarkdownRequest(
                segmentID: segID,
                markdown: sampleMarkdown,
                vaultRoot: fixture.vault.path,
                vault: context.handle,
                width: cfg.width,
                fontSize: cfg.size,
                bodyFont: cfg.bodyFont,
                codeFont: cfg.codeFont,
                dark: cfg.dark,
                increasedContrast: cfg.contrast,
                knowledgeVersion: context.knowledgeVersion,
                diagramService: workspace.diagrams,
                mathService: mathService
            )
            let prepared = try #require(await AgentMarkdownRenderer.shared.prepare(req))
            view.apply(
                prepared: prepared,
                width: CGFloat(cfg.width),
                diagramService: workspace.diagrams,
                vault: context.handle,
                generation: generation
            )
            let h = view.measuredHeight(forWidth: CGFloat(cfg.width))
            #expect(h > 100)
            view.frame = CGRect(x: 0, y: 0, width: CGFloat(cfg.width), height: h)
            window.layoutIfNeeded()
            view.inspectionTextView.layoutSubtreeIfNeeded()

            // 校验窄宽 220 pt 下不会横向撑破侧栏，表格/公式/代码均在容器宽度内。
            let tv = view.inspectionTextView
            #expect(tv.frame.width <= CGFloat(cfg.width) + 0.5)
            #expect(tv.bodyFontSize == cfg.size)
            #expect(tv.bodyFontFamily == cfg.bodyFont)
            #expect(tv.codeFontFamily == cfg.codeFont)
            for media in tv.mediaViews {
                #expect(media.preferredSize.width <= CGFloat(cfg.width) + 0.5)
            }
            for button in tv.codeCopyButtons.values {
                #expect(button.frame.maxX <= CGFloat(cfg.width) + 0.5)
            }
        }

        // 让异步高度回调落地，确认回调次数严格有界（无无限 layout 循环）。
        try? await Task.sleep(for: .milliseconds(80))
        #expect(heightCallbacks <= configs.count * 3)

        // 验证 LRU 缓存上限（64 条）不无界增长且命中有效。
        for i in 0..<72 {
            let req = AgentMarkdownRequest(
                segmentID: UUID(),
                markdown: "Bounded cache entry #\(i)",
                vaultRoot: nil,
                vault: nil,
                width: 240,
                fontSize: 13,
                bodyFont: nil,
                codeFont: nil,
                dark: false,
                increasedContrast: false,
                knowledgeVersion: 0,
                diagramService: workspace.diagrams,
                mathService: .shared
            )
            _ = await AgentMarkdownRenderer.shared.prepare(req)
        }
        #expect(AgentMarkdownRenderer.shared.cachedCount <= 64)

        view.tearDown()
        window.close()
        await fixture.shutdown(application)
    }

    // MARK: - A3: Context chips (+ Note / + Selection), structured preamble & Mock wire prompt

    @Test func contextChipsDedupReplacementStructuredPreambleUserBubbleAndMockWireText() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (application, workspace, _) = try await fixture.makeWorkspace(profiles: [structuredProfile()])

        // 1) 纯函数去重、替换、格式化与前导语校验
        var chips: [AgentContextChip] = []
        #expect(!AgentContextChips.addActiveNote(to: &chips, relpath: "   "))
        #expect(AgentContextChips.addActiveNote(to: &chips, relpath: "guide/Architecture.md"))
        #expect(!AgentContextChips.addActiveNote(to: &chips, relpath: "guide/Architecture.md"))
        #expect(AgentContextChips.addActiveNote(to: &chips, relpath: "Target.md"))
        #expect(chips.count == 2)

        #expect(!AgentContextChips.addSelection(to: &chips, sourcePath: "guide/Architecture.md", text: "   \n ", lineRange: 1...1))
        #expect(AgentContextChips.addSelection(to: &chips, sourcePath: "guide/Architecture.md", text: "First excerpt", lineRange: 3...3))
        #expect(!AgentContextChips.addSelection(to: &chips, sourcePath: "guide/Architecture.md", text: "First excerpt", lineRange: 3...3))
        #expect(AgentContextChips.addSelection(to: &chips, sourcePath: "guide/Architecture.md", text: "Line one\r\n\r\nLine two", lineRange: 3...5))
        #expect(chips.count == 3)

        #expect(chips[0].compactLabel == "Architecture.md")
        #expect(chips[0].tooltip == "guide/Architecture.md")
        #expect(chips[2].tooltip.contains("guide/Architecture.md (L3-L5)"))
        #expect(chips[2].tooltip.contains("Line one Line two"))

        let longExcerpt = String(repeating: "abc ", count: 60)
        let longChip = AgentContextChip.selection(sourcePath: nil, text: longExcerpt, lineRange: nil)
        #expect(longChip.tooltip.hasSuffix("…"))
        #expect(longChip.tooltip.count <= 161)

        #expect(composePromptWithContext(chips: [], userText: "Plain question") == "Plain question")
        let composed = composePromptWithContext(chips: [chips[0], chips[2]], userText: "Please summarize.")
        #expect(composed.hasPrefix("[Context]\n"))
        #expect(composed.contains("- Note: `guide/Architecture.md`\n"))
        #expect(composed.contains("- Selection (`guide/Architecture.md`, L3-L5):\n"))
        #expect(composed.contains("> Line one\n>\n> Line two\n"))
        #expect(composed.hasSuffix("\n---\n\nPlease summarize."))

        let singleLineComposed = composePromptWithContext(
            chips: [.selection(sourcePath: "Target.md", text: "Only one line", lineRange: 2...2)],
            userText: "Check."
        )
        #expect(singleLineComposed.contains("- Selection (`Target.md`, L2):\n> Only one line\n"))

        let noPathComposed = composePromptWithContext(
            chips: [.selection(sourcePath: nil, text: "Detached", lineRange: nil)],
            userText: "Check."
        )
        #expect(noPathComposed.contains("- Selection:\n> Detached\n"))

        // 2) 无打开笔记 / 无选区克制提示边界
        let panel = workspace.agentPanel
        #expect(!panel.attachCurrentNote())
        #expect(workspace.knowledgeMessage != nil)
        workspace.knowledgeMessage = nil
        #expect(!panel.attachCurrentSelection(window: nil))
        #expect(workspace.knowledgeMessage != nil)
        workspace.knowledgeMessage = nil

        // 3) 打开演示笔记、真实视图选区、添加/去重/替换/移除、离线 Mock 核对真实发送的 TurnInput.text
        workspace.openNote("guide/Architecture.md")
        let loaded = await waitUntil { workspace.current?.document != nil && workspace.current?.loading == false }
        #expect(loaded)
        let doc = try #require(workspace.current?.document)
        doc.reading = false

        let window = makeOffscreenWindow()
        let host = NSHostingView(rootView: DocumentSurfaceHost(workspace: workspace, document: doc, path: "guide/Architecture.md"))
        host.frame = window.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 760, height: 560)
        host.autoresizingMask = [.width, .height]
        window.contentView?.addSubview(host)
        window.layoutIfNeeded()

        let editReady = await waitUntil {
            guard let tv = doc.mountedTextView else { return false }
            return !tv.isReading && tv.isEditable && tv.string.contains("First paragraph line.")
        }
        #expect(editReady)
        let editorView = try #require(doc.mountedTextView)

        // 无选区时点击 + Selection 提示不崩
        editorView.setSelectedRange(NSRange(location: 0, length: 0))
        #expect(!panel.attachCurrentSelection(window: window))
        #expect(workspace.knowledgeMessage != nil)
        workspace.knowledgeMessage = nil

        // 选中多行正文 -> 添加笔记与选区芯片 -> 校验去重、替换与单点移除
        let editorNS = editorView.string as NSString
        let selStart = editorNS.range(of: "First paragraph line.").location
        let selEndRange = editorNS.range(of: "Second paragraph line.")
        let multiRange = NSRange(location: selStart, length: NSMaxRange(selEndRange) - selStart)
        editorView.setSelectedRange(multiRange)

        #expect(panel.attachCurrentNote())
        #expect(!panel.attachCurrentNote()) // 同路径去重
        #expect(panel.attachCurrentSelection(window: window))
        #expect(panel.contextChips.count == 2)

        // 替换选区
        let thirdRange = editorNS.range(of: "Third paragraph line.")
        editorView.setSelectedRange(thirdRange)
        #expect(panel.attachCurrentSelection(window: window))
        #expect(panel.contextChips.count == 2)
        if case let .selection(sourcePath, text, lineRange) = panel.contextChips[1] {
            #expect(sourcePath == "guide/Architecture.md")
            #expect(text == "Third paragraph line.")
            #expect(lineRange == 5...5)
        } else {
            Issue.record("Expected selection chip at index 1")
        }

        // 移除后重添
        panel.removeContextChip(id: panel.contextChips[0].id)
        #expect(panel.contextChips.count == 1)
        #expect(panel.attachCurrentNote())
        #expect(panel.contextChips.count == 2)

        // 发送至离线 Mock ACP，校验实际发出 wire prompt 与用户气泡分离
        let mockScript = #"""
        {
          "rules": [
            { "method": "initialize", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "protocolVersion": 1 } } },
            { "method": "session/new", "reply": { "jsonrpc": "2.0", "id": "$id", "result": { "sessionId": "acp-ctx-1" } } },
            {
              "method": "session/prompt",
              "frames": [
                {
                  "jsonrpc": "2.0",
                  "method": "session/update",
                  "params": {
                    "sessionId": "acp-ctx-1",
                    "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Received context." } }
                  }
                },
                { "jsonrpc": "2.0", "id": "$id", "result": { "stopReason": "end_turn" } }
              ]
            }
          ]
        }
        """#
        let factory = try MockFactory(scriptJSON: mockScript)
        panel.runtimeFactory = factory
        panel.submitPrompt("Refine this paragraph.")

        // 发送入队后立即清空一次性芯片，用户气泡只保留原始问题与紧凑徽标
        #expect(panel.contextChips.isEmpty)
        guard case let .user(userMsg) = panel.timeline.first else {
            Issue.record("Expected user message")
            window.close()
            await fixture.shutdown(application)
            return
        }
        #expect(userMsg.text == "Refine this paragraph.")
        #expect(!userMsg.text.contains("[Context]"))
        #expect(userMsg.contextBadges.count == 2)

        let turnDone = await waitUntil { panel.phase == .ready }
        #expect(turnDone)

        let outbound = factory.handle.mockOutboundLines().joined(separator: "\n")
        #expect(outbound.contains("[Context]"))
        #expect(outbound.contains("- Note: `guide/Architecture.md`"))
        #expect(outbound.contains("- Selection (`guide/Architecture.md`, L5):"))
        #expect(outbound.contains("> Third paragraph line."))
        #expect(outbound.contains("Refine this paragraph."))

        // 4) 阅读态选区同样可经 SendToTerminalSelection 附加
        await workspace.toggleCurrentView()
        let readingReady = await waitUntil {
            guard let tv = doc.mountedTextView else { return false }
            return tv.isReading && tv.string.contains("First paragraph line.")
        }
        #expect(readingReady)
        let readingView = try #require(doc.mountedTextView)
        let readRange = (readingView.string as NSString).range(of: "First paragraph line.")
        readingView.setSelectedRange(readRange)
        #expect(panel.attachCurrentSelection(window: window))
        #expect(panel.contextChips.count == 1)

        window.close()
        await fixture.shutdown(application)
    }

    // MARK: - A4: Insert at Cursor (4 positive flows + single-step undo + 4 rejection guards)

    @Test func insertAtCursorFourPositiveFlowsSingleStepUndoAndFourRejectionGuards() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (application, workspace, _) = try await fixture.makeWorkspace(profiles: [structuredProfile()])

        let payload = "\n## Inserted Reply\n\n- Check [[Target]] with $E = mc^2$\n"

        // 拒插边界 1：无打开笔记
        #expect(await workspace.insertAgentReplyAtCursor(payload) == false)
        #expect(workspace.knowledgeMessage != nil)
        workspace.knowledgeMessage = nil

        // 拒插边界 2：.mmd 图表文件
        workspace.openNote("diagram.mmd")
        let mmdLoaded = await waitUntil { workspace.current?.document != nil && workspace.current?.loading == false }
        #expect(mmdLoaded)
        let mmdDoc = try #require(workspace.current?.document)
        let mmdBefore = mmdDoc.text
        #expect(await workspace.insertAgentReplyAtCursor(payload) == false)
        #expect(workspace.knowledgeMessage != nil)
        #expect(mmdDoc.text == mmdBefore)
        #expect(!mmdDoc.dirty)
        workspace.knowledgeMessage = nil

        // 打开 Markdown 笔记并挂载真实 SwiftUI 表面
        workspace.openNote("guide/Architecture.md")
        let archLoaded = await waitUntil { workspace.current?.path == "guide/Architecture.md" && workspace.current?.document != nil }
        #expect(archLoaded)
        let doc = try #require(workspace.current?.document)
        doc.reading = false

        let window = makeOffscreenWindow()
        let host = NSHostingView(rootView: DocumentSurfaceHost(workspace: workspace, document: doc, path: "guide/Architecture.md"))
        host.frame = window.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 760, height: 560)
        host.autoresizingMask = [.width, .height]
        window.contentView?.addSubview(host)
        window.layoutIfNeeded()

        let editReady = await waitUntil {
            guard let tv = doc.mountedTextView else { return false }
            return !tv.isReading && tv.isEditable && tv.string.contains("First paragraph line.")
        }
        #expect(editReady)
        let editView = try #require(doc.mountedTextView)

        // 正向场景 ①：编辑态光标中段插入 + 单步 undo 字节级还原
        let before1 = editView.string
        let anchor1 = (before1 as NSString).range(of: "Second paragraph line.").location
        editView.setSelectedRange(NSRange(location: anchor1, length: 0))
        #expect(await workspace.insertAgentReplyAtCursor(payload) == true)
        let expected1 = (before1 as NSString).replacingCharacters(in: NSRange(location: anchor1, length: 0), with: payload)
        #expect(editView.string == expected1)
        #expect(doc.dirty)
        let rustAfter1 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustAfter1 == expected1)

        editView.undoManager?.undo()
        #expect(editView.string == before1)
        let rustUndo1 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustUndo1 == before1)

        // 正向场景 ②：编辑态带选区替换 + 单步 undo 字节级还原
        let before2 = editView.string
        let selRange2 = (before2 as NSString).range(of: "Second paragraph line.")
        editView.setSelectedRange(selRange2)
        #expect(await workspace.insertAgentReplyAtCursor(payload) == true)
        let expected2 = (before2 as NSString).replacingCharacters(in: selRange2, with: payload)
        #expect(editView.string == expected2)
        #expect(doc.dirty)
        let rustAfter2 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustAfter2 == expected2)

        editView.undoManager?.undo()
        #expect(editView.string == before2)
        let rustUndo2 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustUndo2 == before2)

        // 拒插边界 3：只读 / 锁定 / 恢复冲突
        doc.readOnlyReason = "document.read_only"
        #expect(await workspace.insertAgentReplyAtCursor(payload) == false)
        #expect(editView.string == before2)
        #expect(workspace.knowledgeMessage != nil)
        doc.readOnlyReason = nil

        doc.issue = .recovery
        #expect(await workspace.insertAgentReplyAtCursor(payload) == false)
        #expect(editView.string == before2)
        doc.issue = .none

        doc.knowledgeRenameLocked = true
        #expect(await workspace.insertAgentReplyAtCursor(payload) == false)
        #expect(editView.string == before2)
        doc.knowledgeRenameLocked = false

        doc.externalFormatLocked = true
        #expect(await workspace.insertAgentReplyAtCursor(payload) == false)
        #expect(editView.string == before2)
        doc.externalFormatLocked = false

        // 拒插边界 4：IME 组合输入中
        doc.marked = true
        #expect(await workspace.insertAgentReplyAtCursor(payload) == false)
        #expect(editView.string == before2)
        doc.marked = false

        // 正向场景 ④：表格原位格内编辑中 -> 先提交格内草稿再插入 -> 单步 undo 仅还原插入并保留已提交单元格草稿
        let mediaReady = await waitUntil {
            editView.mediaViews.contains { $0.tableCanvas != nil }
        }
        #expect(mediaReady)
        let tableMedia = try #require(editView.mediaViews.first { $0.tableCanvas != nil })
        editView.tableEditor.beginEditing(mediaView: tableMedia, row: 1, column: 1)
        #expect(editView.tableEditor.isActive)
        editView.tableEditor.cellEditor.string = "NativeUpdated"
        #expect(doc.hasUncommittedTableDraft)

        #expect(await workspace.insertAgentReplyAtCursor(payload) == true)
        #expect(!editView.tableEditor.isActive)
        #expect(editView.string.contains("NativeUpdated"))
        #expect(editView.string.contains("## Inserted Reply"))
        let rustAfter4 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustAfter4 == editView.string)

        // 单次 undo 还原整段插入，同时保留已提交的表格格内改动
        editView.undoManager?.undo()
        #expect(!editView.string.contains("## Inserted Reply"))
        #expect(editView.string.contains("NativeUpdated"))
        let rustUndo4 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustUndo4 == editView.string)

        // 先落盘再切阅读态，验证正向场景 ③：阅读态自动切编辑态插入 + 单步 undo
        await doc.saveNow()
        await workspace.toggleCurrentView()
        let readingReady = await waitUntil {
            doc.reading && doc.mountedTextView?.isReading == true
        }
        #expect(readingReady)

        let before3 = try await doc.io.perform { try $0.snapshot().text }
        #expect(await workspace.insertAgentReplyAtCursor(payload) == true)
        #expect(!doc.reading)
        let switchedEditView = try #require(doc.mountedTextView)
        #expect(!switchedEditView.isReading)
        #expect(switchedEditView.string.contains("## Inserted Reply"))
        #expect(doc.dirty)
        let rustAfter3 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustAfter3 == switchedEditView.string)

        switchedEditView.undoManager?.undo()
        #expect(switchedEditView.string == before3)
        let rustUndo3 = try await doc.io.perform { try $0.snapshot().text }
        #expect(rustUndo3 == before3)

        window.close()
        await fixture.shutdown(application)
    }

    // MARK: - A5: Lifecycle, vault switch, reset, dismantle, dark clip-view fix & zero retain cycle

    @Test func lifecycleVaultSwitchResetDismantleDarkClipViewAndZeroRetainCycle() async throws {
        let fixture = try Fixture()
        defer { fixture.cleanup() }
        let (application, workspace, context) = try await fixture.makeWorkspace(profiles: [structuredProfile()])

        // 1) 验证 AgentComposerTextView 已修复 clip-view 深色灰底隐患
        let composer = AgentComposerTextView(
            text: .constant(""),
            isFocused: .constant(false),
            hasMarkedText: .constant(false),
            contentHeight: .constant(42),
            focusRequest: 0,
            onSubmit: {}
        )
        let scrollView = NSScrollView()
        scrollView.drawsBackground = false
        scrollView.contentView.drawsBackground = false
        let composerHost = NSHostingView(rootView: composer.frame(width: 260, height: 48))
        composerHost.frame = NSRect(x: 0, y: 0, width: 260, height: 48)
        composerHost.layoutSubtreeIfNeeded()
        func findScrollViews(in view: NSView) -> [NSScrollView] {
            var res: [NSScrollView] = []
            if let s = view as? NSScrollView { res.append(s) }
            for sub in view.subviews { res.append(contentsOf: findScrollViews(in: sub)) }
            return res
        }
        let mountedScrolls = findScrollViews(in: composerHost)
        #expect(!mountedScrolls.isEmpty)
        for s in mountedScrolls {
            #expect(!s.drawsBackground)
            #expect(!s.contentView.drawsBackground)
        }

        // 2) 验证 AgentMarkdownContentView 销毁后零强引用环
        let md = """
        ## Leak Check

        Text with [[Target]], #tag, $x^2$, and:

        ```swift
        let ok = true
        ```

        | A | B |
        | --- | --- |
        | 1 | 2 |

        ```mermaid
        flowchart LR
          A --> B
        ```
        """
        let req = AgentMarkdownRequest(
            segmentID: UUID(),
            markdown: md,
            vaultRoot: fixture.vault.path,
            vault: context.handle,
            width: 300,
            fontSize: 13,
            bodyFont: nil,
            codeFont: nil,
            dark: true,
            increasedContrast: false,
            knowledgeVersion: context.knowledgeVersion,
            diagramService: workspace.diagrams,
            mathService: .shared
        )
        let prepared = try #require(await AgentMarkdownRenderer.shared.prepare(req))

        weak var weakMarkdownView: AgentMarkdownContentView?
        do {
            let window = makeOffscreenWindow(width: 360, height: 480)
            let strongView = AgentMarkdownContentView(frame: CGRect(x: 0, y: 0, width: 300, height: 40))
            weakMarkdownView = strongView
            window.contentView?.addSubview(strongView)
            strongView.apply(
                prepared: prepared,
                width: 300,
                diagramService: workspace.diagrams,
                vault: context.handle,
                generation: 1
            )
            _ = strongView.measuredHeight(forWidth: 300)
            strongView.tearDown()
            strongView.removeFromSuperview()
            window.close()
        }
        try? await Task.sleep(for: .milliseconds(50))
        #expect(weakMarkdownView == nil)

        // 3) 切库与 stopAndReset 清空 contextChips 与 timeline，独立 AgentPanelModel 释放无环
        let panel = workspace.agentPanel
        panel.addActiveNoteChip("guide/Architecture.md")
        panel.addSelectionChip(sourcePath: "guide/Architecture.md", text: "excerpt", lineRange: 1...2)
        #expect(panel.contextChips.count == 2)
        await panel.stopAndReset()
        #expect(panel.contextChips.isEmpty)
        #expect(panel.timeline.isEmpty)
        #expect(panel.phase == .idle)

        // 切换第二个库时自动清空芯片与时间线
        panel.addActiveNoteChip("Target.md")
        #expect(panel.contextChips.count == 1)
        let vault2URL = fixture.directory.appendingPathComponent("vault2", isDirectory: true)
        try FileManager.default.createDirectory(at: vault2URL, withIntermediateDirectories: true)
        try "# Second\n".write(to: vault2URL.appendingPathComponent("Second.md"), atomically: true, encoding: .utf8)
        let context2 = VaultContext(handle: try fixture.core.openVault(path: vault2URL.path))
        application.contexts[context2.root] = context2
        await workspace.attach(context2, state: nil)
        #expect(panel.contextChips.isEmpty)
        #expect(panel.timeline.isEmpty)

        weak var weakPanel: AgentPanelModel?
        do {
            let isolated = AgentPanelModel(userDefaults: fixture.userDefaults)
            weakPanel = isolated
            isolated.addActiveNoteChip("a.md")
            await isolated.stopAndReset()
        }
        #expect(weakPanel == nil)

        await fixture.shutdown(application)
    }
}
