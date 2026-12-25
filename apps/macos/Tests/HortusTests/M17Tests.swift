import AppKit
import HortusApple
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M17Tests {
    private func ready(_ fixture: EditingTests.Fixture) async throws {
        try await fixture.ready()
        for _ in 0..<500 {
            if !fixture.coordinator.styling.pending {
                fixture.layoutHost()
                return
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        Issue.record("等待编辑态样式与排版超时")
    }

    private func offset(_ needle: String, in text: String) throws -> Int {
        let location = (text as NSString).range(of: needle).location
        try #require(location != NSNotFound, "缺少样本片段 \(needle)")
        return location
    }

    private func fragment(_ view: DiagramTextView, at offset: Int) throws -> NoteLayoutFragment {
        let manager = try #require(view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        manager.ensureLayout(for: content.documentRange)
        let location = try #require(content.location(content.documentRange.location, offsetBy: offset))
        return try #require(manager.textLayoutFragment(for: location) as? NoteLayoutFragment)
    }

    private func paragraph(_ view: DiagramTextView, at offset: Int) throws -> NSAttributedString {
        let storage = try #require(view.diagramStorage)
        let range = (view.string as NSString).lineRange(for: NSRange(location: offset, length: 0))
        return try #require(storage.textContentStorage(storage, textParagraphWith: range)).attributedString
    }

    // MARK: - A2：类 Typora 源码模式（⌘/）全闭环回归

    @Test func sourceModeCleanlyTogglesLivePreviewAndRawMarkdownWithUndoPreserved() async throws {
        let source = """
        ---
        title: SourceMode
        ---

        # Heading

        Paragraph with **bold** and $x^2$.

        ```rust
        fn main() {
            let value = 42;
        }
        ```

        | ColA | ColB |
        | --- | --- |
        | 1 | 2 |

        $$
        a + b = c
        $$

        ```mermaid
        flowchart LR
            A --> B
        ```

        Tail line
        """
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let tail = try offset("Tail line", in: source)
        f.view.setSelectedRange(NSRange(location: tail, length: 0))
        f.layoutHost()

        // 实时预览态确认有块级替换、折叠与复制按钮
        #expect(!f.view.collapsedTypography.isEmpty)
        #expect(!f.view.diagramViews.isEmpty)
        #expect(!f.view.mediaViews.isEmpty)
        #expect(!f.view.mathViews.isEmpty)
        #expect(!f.view.codeCopyButtons.isEmpty)

        // 先做一次正常编辑写入原生 Undo 栈
        f.view.breakUndoCoalescing()
        f.view.insertText("!", replacementRange: NSRange(location: f.view.sourceUTF16Length, length: 0))
        f.view.breakUndoCoalescing()
        try await ready(f)
        #expect(f.view.undoManager?.canUndo == true)

        // 切入源码模式：全篇原始 Markdown 可见，零块替换/零折叠/零复制按钮，且保留语义着色与 Undo 栈
        f.view.setSourceMode(true)
        f.layoutHost()
        #expect(f.view.sourceMode)
        #expect(!f.view.isLivePreviewDocument)
        #expect(f.view.diagramViews.isEmpty)
        #expect(f.view.mediaViews.isEmpty)
        #expect(f.view.mathViews.isEmpty)
        #expect(f.view.inlineMathViews.isEmpty)
        #expect(f.view.collapsedTypography.isEmpty)
        #expect(f.view.codeCopyButtons.isEmpty)
        #expect(f.view.diagramStorage?.diagrams.isEmpty == true)
        #expect(f.view.diagramStorage?.inlineMedia.isEmpty == true)
        #expect(try paragraph(f.view, at: 0).string == "---\n")
        let rustLine = try offset("fn main()", in: f.view.string)
        let rustPara = try paragraph(f.view, at: rustLine)
        #expect(rustPara.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor != nil)
        // 源码模式切换本身绝不污染 Undo 栈；原编辑仍可单步撤销
        #expect(f.view.undoManager?.canUndo == true)
        f.view.undoManager?.undo()
        #expect(f.view.string == source)
        #expect(f.view.undoManager?.canUndo == false)
        #expect(f.view.undoManager?.canRedo == true)

        // 切回实时预览：重新恢复折叠与卡片（先滚回文首使顶部代码块进入可见视口，验证按需挂载的复制按钮）
        f.view.setSourceMode(false)
        try await ready(f)
        f.scroll.contentView.scroll(to: NSPoint(x: 0, y: f.view.minScrollY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        f.layoutHost()
        #expect(!f.view.sourceMode)
        #expect(f.view.isLivePreviewDocument)
        #expect(!f.view.collapsedTypography.isEmpty)
        #expect(!f.view.diagramViews.isEmpty)
        #expect(!f.view.mediaViews.isEmpty)
        #expect(!f.view.codeCopyButtons.isEmpty)
        await f.close()
    }

    @Test func sourceModeFromActiveTableCellCommitsDraftAndReturnsFocus() async throws {
        let source = "Before\n\n| Name | Value |\n| --- | --- |\n| alpha | beta |\n\nAfter\n"
        let f = try M15Tests.TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        try f.clickCell(media: media, row: 1, column: 1)
        #expect(f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === f.view.tableEditor.cellEditor)

        // 确认 TableCellEditorTextView 不吞掉 ⌘/ 等效键
        let slashEvent = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command],
            timestamp: 0, windowNumber: f.window.windowNumber, context: nil,
            characters: "/", charactersIgnoringModifiers: "/", isARepeat: false, keyCode: 44
        ))
        #expect(f.view.tableEditor.cellEditor.performKeyEquivalent(with: slashEvent) == false)

        // 在单元格内修改草稿后切入源码模式
        f.view.tableEditor.cellEditor.string = "updated"
        f.view.setSourceMode(true)
        f.layoutHost()

        #expect(f.view.sourceMode)
        #expect(!f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === f.view)
        #expect(f.view.string.contains("updated"))
        let updatedRange = (f.view.string as NSString).range(of: "updated")
        #expect(updatedRange.location != NSNotFound)
        #expect(abs(f.view.selectedRange().location - updatedRange.location) <= 2)
        await f.close()
    }

    @Test func sourceModeWorkspaceTransitionsReadingMmdAndPerTabIsolation() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m17-ws-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let noteA = dir.appendingPathComponent("a.md")
        let noteB = dir.appendingPathComponent("b.md")
        let noteMmd = dir.appendingPathComponent("chart.mmd")
        try "# Note A\n\n```swift\nlet a = 1\n```\n".write(to: noteA, atomically: true, encoding: .utf8)
        try "# Note B\n\nPlain text\n".write(to: noteB, atomically: true, encoding: .utf8)
        try "flowchart LR\n  A --> B\n".write(to: noteMmd, atomically: true, encoding: .utf8)

        let core = try WorkspaceCore()
        let application = ApplicationWorkspace()
        application.core = core
        application.configure(application.initial)
        let workspace = application.initial.workspace
        let handle = try core.openVault(path: dir.path)
        let context = VaultContext(handle: handle)
        await workspace.attach(context, state: nil)

        workspace.openNote("a.md")
        workspace.openNote("b.md")
        workspace.openNote("chart.mmd")
        for _ in 0..<400 {
            if workspace.tabs.count == 3 && workspace.tabs.allSatisfy({ !$0.loading && $0.document != nil }) { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(workspace.tabs.allSatisfy { $0.document != nil })

        let shell = application.vaultController(for: application.initial)
        let window = try #require(shell.window)
        defer { window.close() }
        TestWindowSupport.present(window)
        let toolbar = try #require(window.toolbar)

        // .mmd 文件不支持源码模式切换
        workspace.selected = "chart.mmd"
        #expect(!workspace.canToggleSourceMode)
        await workspace.toggleCurrentSourceMode()
        #expect(workspace.current?.document?.sourceMode == false)
        try await Task.sleep(for: .milliseconds(180))
        #expect(!toolbar.items.contains { $0.itemIdentifier.rawValue == "source-mode" })

        // 阅读态下按 ⌘/ 保持阅读态并切入只读源码模式
        workspace.selected = "a.md"
        let docA = try #require(workspace.current?.document)
        docA.reading = true
        docA.sourceMode = false
        #expect(workspace.canToggleSourceMode)
        await workspace.toggleCurrentSourceMode()
        #expect(docA.reading == true)
        #expect(docA.sourceMode == true)
        try await Task.sleep(for: .milliseconds(180))
        window.layoutIfNeeded()
        func frame(_ name: String) throws -> NSRect {
            let view = try #require(toolbar.visibleItems?.first { $0.itemIdentifier.rawValue == name }?.view)
            return view.convert(view.bounds, to: nil)
        }
        let tabs = try frame("editor-tabs")
        #expect(try frame("source-mode").maxX <= tabs.minX)
        #expect(try frame("read-edit-toggle").minX >= tabs.maxX)

        // 同一标签页「阅读（只读源码）→ 编辑（源码模式）→ 阅读（只读源码）」保留 sourceMode == true
        await workspace.toggleCurrentView()
        #expect(docA.reading == false)
        #expect(docA.sourceMode == true)
        await workspace.toggleCurrentView()
        #expect(docA.reading == true)
        #expect(docA.sourceMode == true)

        // 多标签页 sourceMode 彼此独立
        workspace.selected = "b.md"
        let docB = try #require(workspace.current?.document)
        #expect(docB.sourceMode == false)
        #expect(docA.sourceMode == true)

        await workspace.releaseDocuments()
        await context.close()
    }

    @Test func sourceModeStaleBlockGuardPreventsFoldingOldLineNumbers() async throws {
        let source = """
        ---
        title: StaleGuard
        ---

        Intro line

        ```swift
        let marker = 99
        ```

        | H1 | H2 |
        | --- | --- |
        | v1 | v2 |

        End
        """
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        f.view.setSelectedRange(NSRange(location: f.view.sourceUTF16Length, length: 0))
        f.layoutHost()
        #expect(f.view.collapsedTypography.count == 2)

        // 开启源码模式并在前文插入多行新内容
        f.view.setSourceMode(true)
        let prefixInsert = "Line 1 inserted\nLine 2 inserted\nLine 3 inserted\nLine 4 inserted\n\n"
        let introPos = try offset("Intro line", in: f.view.string)
        f.view.insertText(prefixInsert, replacementRange: NSRange(location: introPos, length: 0))

        // 立即切回实时预览（不等异步样式回包）：绝不能拿修改前的旧行号折叠错误文本
        f.view.setSourceMode(false)
        #expect(f.view.collapsedTypography.isEmpty)
        let insertedPos = try offset("Line 2 inserted", in: f.view.string)
        #expect(try fragment(f.view, at: insertedPos).replacement == nil)

        // 待新 revision 同步完成后，精准折叠新的代码块与 Frontmatter 范围
        try await ready(f)
        f.layoutHost()
        #expect(try fragment(f.view, at: insertedPos).replacement == nil)
        let fencePos = try offset("```swift", in: f.view.string)
        #expect(try fragment(f.view, at: fencePos).replacement == .zero)
        let bodyPos = try offset("let marker = 99", in: f.view.string)
        #expect(try fragment(f.view, at: bodyPos).replacement == nil)
        #expect(try fragment(f.view, at: bodyPos).codeBlockHead)
        await f.close()
    }

    @Test func sourceModeAnchorPreservesViewportOffset() async throws {
        // 长文切入/退出源码模式视口保锚不大幅跳动
        var lines: [String] = []
        for i in 0..<80 {
            lines.append("Paragraph line \(i) with **bold** content.")
            if i % 15 == 5 {
                lines.append("```swift\nlet n = \(i)\n```")
            }
        }
        let source = lines.joined(separator: "\n\n") + "\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let midPos = try offset("Paragraph line 45", in: source)
        f.view.revealCharacter(at: midPos, length: 0, alignTop: false, viewportOffset: 140)
        f.layoutHost()
        let beforeOffset = try #require(f.view.viewportOffsetForCharacter(at: midPos))

        f.view.setSourceMode(true)
        f.layoutHost()
        let inSourceOffset = try #require(f.view.viewportOffsetForCharacter(at: midPos))
        #expect(abs(inSourceOffset - beforeOffset) <= 8)

        f.view.setSourceMode(false)
        try await ready(f)
        f.layoutHost()
        let backOffset = try #require(f.view.viewportOffsetForCharacter(at: midPos))
        #expect(abs(backOffset - beforeOffset) <= 8)
        await f.close()
    }

    // MARK: - A3：代码块原位编辑、实时词法高亮与围栏安全回归

    @Test func codeSyntaxHighlighterCoversAllLanguagesAndSemanticsSafely() {
        let samples: [(String, String)] = [
            ("rust", "#[derive(Debug)]\nfn main() -> Result<i32, String> {\n    // comment\n    let s = r#\"hello\"#;\n    println!(\"{}\", 42);\n    Ok(0)\n}"),
            ("python", "@decorator\ndef greet(name: str) -> int:\n    \"\"\"doc\n    string\"\"\"\n    # comment\n    return len(f\"hi {name}\") + 1"),
            ("tsx", "@sealed\nexport async function run(x: number): Promise<string> {\n    /* multi\n       comment */\n    return `val=${x}`;\n}"),
            ("c", "#include <stdio.h>\nint main(void) { /* ok */ return 0; }"),
            ("cpp", "#include <vector>\nconstexpr int add(int a) { return a + 1; }"),
            ("go", "package main\nfunc main() { var x int = 7; _ = `raw` }"),
            ("kotlin", "@JvmStatic\nfun compute(n: Int): String = \"ok\""),
            ("swift", "@MainActor\nstruct Box { let count: Int = 3\n let s = \"\"\"\nline\n\"\"\"\n func go() {} }"),
            ("bash", "#!/bin/zsh\nFOO=\"bar\"\necho --flag $FOO 123"),
            ("jsonc", "{\n  // comment\n  \"key\": \"value\",\n  \"count\": 42,\n  \"ok\": true\n}"),
            ("toml", "[package]\nname = \"hortus\"\nversion = 1\n# note"),
            ("yaml", "title: \"demo\"\ncount: 10\nenabled: true # comment"),
            ("sql", "-- query\nSELECT id, name FROM notes WHERE count > 5;"),
            ("html", "<!-- comment -->\n<div class=\"card\">Hello</div>"),
            ("scss", "/* style */\n@media screen { .card { color: #ff00aa; width: 12px; } }"),
            ("unknown-lang", "# generic\nfunc test() { return \"ok\" + 9 }"),
        ]

        var seenKinds = Set<CodeSyntaxKind>()
        for (lang, code) in samples {
            let spans = CodeSyntaxHighlighter.highlight(code: code, language: lang)
            #expect(!spans.isEmpty, "语言 \(lang) 应产出词法高亮区间")
            let utf16Len = (code as NSString).length
            for span in spans {
                #expect(span.range.location >= 0)
                #expect(span.range.length > 0)
                #expect(NSMaxRange(span.range) <= utf16Len)
                seenKinds.insert(span.kind)
            }
        }
        #expect(seenKinds == Set(CodeSyntaxKind.allCases))

        // 边界输入：空串、Emoji/中文代理对、未闭合注释与字符串绝不越界或崩溃
        let edgeCases = ["", "/* unclosed", "\"unclosed", "\"\"\"triple unclosed", "let emoji = \"😀🎉中文\" // 注释🚀"]
        for edge in edgeCases {
            let spans = CodeSyntaxHighlighter.highlight(code: edge, language: "swift")
            let len = (edge as NSString).length
            for span in spans {
                #expect(span.range.location >= 0 && NSMaxRange(span.range) <= len)
            }
        }

        // 围栏语言解析
        #expect(CodeSyntaxHighlighter.extractFenceLanguage(openingLine: "```swift\n") == "swift")
        #expect(CodeSyntaxHighlighter.extractFenceLanguage(openingLine: "  ~~~rust title=\"a\"\n") == "rust")
        #expect(CodeSyntaxHighlighter.extractFenceLanguage(openingLine: "> ```python\n") == "python")
        #expect(CodeSyntaxHighlighter.extractFenceLanguage(openingLine: "```\n") == nil)
    }

    @Test func codeBlockInPlaceEditingKeepsFencesFoldedForClickTypingIMEAndUndo() async throws {
        let source = "Intro\n\n```swift\nlet alpha = 1\nlet beta = 2\n```\n\nOutro\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let fenceOffset = try offset("```swift", in: source)
        let alphaOffset = try offset("alpha", in: source)

        // 光标进入代码正文、选词、键入文本：围栏始终保持折叠
        f.view.setSelectedRange(NSRange(location: alphaOffset, length: 5))
        f.layoutHost()
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)
        #expect(f.view.collapsedTypographyBlock(at: alphaOffset) != nil)

        f.view.breakUndoCoalescing()
        f.view.insertText("gamma", replacementRange: NSRange(location: alphaOffset, length: 5))
        f.view.breakUndoCoalescing()
        f.layoutHost()
        #expect(f.view.string.contains("let gamma = 1"))
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)

        // 中文 IME 组合与提交：围栏始终保持折叠且 UTF-16 长度准确
        let endOfBeta = try offset("let beta = 2", in: f.view.string) + "let beta = 2".utf16.count
        f.view.setSelectedRange(NSRange(location: endOfBeta, length: 0))
        f.view.setMarkedText(" // zhu", selectedRange: NSRange(location: 7, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(f.view.hasMarkedText())
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)
        f.view.insertText(" // 注释", replacementRange: NSRange(location: NSNotFound, length: 0))
        f.layoutHost()
        #expect(!f.view.hasMarkedText())
        #expect(f.view.string.contains("let beta = 2 // 注释"))
        #expect(f.view.textStorage?.length == (f.view.string as NSString).length)
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)

        // 原生 Undo/Redo 单步可逆
        f.view.undoManager?.undo()
        #expect(!f.view.string.contains(" // 注释"))
        f.view.undoManager?.undo()
        #expect(f.view.string == source)
        f.view.undoManager?.redo()
        #expect(f.view.string.contains("let gamma = 1"))
        await f.close()
    }

    @Test func emptyBodyCodeBlockStaysFoldedAndEditable() async throws {
        let source = "Above\n\n```swift\n\n```\n\nBelow\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let fenceOffset = try offset("```swift", in: source)
        let bodyOffset = fenceOffset + "```swift\n".utf16.count
        #expect(f.view.collapsedTypography.count == 1)
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)

        // 光标落入空正文行并键入代码，围栏保持折叠
        f.view.setSelectedRange(NSRange(location: bodyOffset, length: 0))
        f.layoutHost()
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)
        f.view.insertText("let empty = false", replacementRange: NSRange(location: bodyOffset, length: 0))
        f.layoutHost()
        #expect(f.view.string.contains("```swift\nlet empty = false\n```"))
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)
        await f.close()
    }

    @Test func codeBlockTabShiftTabAndReturnAutoIndentWithoutBreakingLists() async throws {
        let source = "- list item\n\n```swift\nfunc demo() {\n    let a = 1\n    let b = 2\n}\n```\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)

        // 1. 单光标 Tab 插入 4 空格
        let funcPos = try offset("func demo()", in: f.view.string)
        f.view.setSelectedRange(NSRange(location: funcPos, length: 0))
        f.view.insertTab(nil)
        #expect(f.view.string.contains("    func demo() {"))

        // 2. Shift+Tab 单行反缩进
        f.view.insertBacktab(nil)
        #expect(f.view.string.contains("\nfunc demo() {"))

        // 3. 多行选区 Tab / Shift+Tab 批量缩进并保持选区
        let aPos = try offset("    let a = 1", in: f.view.string)
        let bEnd = try offset("    let b = 2", in: f.view.string) + "    let b = 2".utf16.count
        f.view.setSelectedRange(NSRange(location: aPos, length: bEnd - aPos))
        f.view.insertTab(nil)
        #expect(f.view.string.contains("        let a = 1\n        let b = 2"))
        #expect(f.view.selectedRange().length > 0)
        f.view.insertBacktab(nil)
        #expect(f.view.string.contains("    let a = 1\n    let b = 2"))

        // 4. Return 自动继承当前行前导缩进，单步 Undo 可撤销
        let aLineEnd = try offset("    let a = 1", in: f.view.string) + "    let a = 1".utf16.count
        f.view.setSelectedRange(NSRange(location: aLineEnd, length: 0))
        f.view.insertNewline(nil)
        #expect(f.view.string.contains("    let a = 1\n    \n    let b = 2"))
        f.view.undoManager?.undo()
        #expect(f.view.string.contains("    let a = 1\n    let b = 2"))

        // 5. 块外列表续写与缩进保持原行为无回归
        let listEnd = try offset("- list item", in: f.view.string) + "- list item".utf16.count
        f.view.setSelectedRange(NSRange(location: listEnd, length: 0))
        f.view.insertNewline(nil)
        #expect(f.view.string.hasPrefix("- list item\n- \n"))
        f.view.insertTab(nil)
        #expect(f.view.string.hasPrefix("- list item\n    - \n"))
        await f.close()
    }

    @Test func codeBlockDeleteGuardsProtectHiddenFences() async throws {
        let source = "Top\n\n```swift\nlet safe = 1\n```\n\nBottom\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let bodyStart = try offset("let safe = 1", in: source)
        let bodyEnd = bodyStart + "let safe = 1".utf16.count

        // 首行行首 Backspace 拦截不吞隐藏开围栏
        f.view.setSelectedRange(NSRange(location: bodyStart, length: 0))
        f.view.deleteBackward(nil)
        f.view.deleteWordBackward(nil)
        #expect(f.view.string == source)

        // 末行行尾 Forward Delete 拦截不吞隐藏闭围栏
        f.view.setSelectedRange(NSRange(location: bodyEnd, length: 0))
        f.view.deleteForward(nil)
        f.view.deleteWordForward(nil)
        #expect(f.view.string == source)
        await f.close()
    }

    @Test func codeBlockFenceCollisionAutoExpandsOpeningAndClosingFences() async throws {
        let source = "Doc\n\n```markdown\nhello\n```\n\nEnd\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let bodyEnd = try offset("hello", in: source) + "hello".utf16.count

        // 在 ``` 代码块正文内粘贴包含 ``` 的多行片段，自动扩容外层围栏为 ````
        let snippet = "\n```swift\nlet nested = true\n```"
        f.view.setSelectedRange(NSRange(location: bodyEnd, length: 0))
        f.view.insertText(snippet, replacementRange: NSRange(location: bodyEnd, length: 0))
        f.layoutHost()

        let expected = "Doc\n\n````markdown\nhello\n```swift\nlet nested = true\n```\n````\n\nEnd\n"
        #expect(f.view.string == expected)
        #expect(f.view.collapsedTypography.count == 1)
        let openPos = try offset("````markdown", in: f.view.string)
        #expect(try fragment(f.view, at: openPos).replacement == .zero)

        // 单步原生 Undo 同时撤销插入正文与围栏扩容
        f.view.undoManager?.undo()
        #expect(f.view.string == source)
        await f.close()
    }

    @Test func codeBlockCopyButtonCopiesPureBodyWithoutStealingFocusOrUnfolding() async throws {
        let source = "Intro\n\n```python\ndef add(a, b):\n    return a + b\n```\n\nOutro\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let bodyStart = try offset("def add(a, b):", in: source)
        f.window.makeFirstResponder(f.view)
        f.view.setSelectedRange(NSRange(location: bodyStart + 4, length: 0))
        f.layoutHost()

        let copyButton = try #require(f.view.codeCopyButtons[bodyStart])
        #expect(!copyButton.isHidden)
        #expect(!copyButton.acceptsFirstResponder)

        NSPasteboard.general.clearContents()
        copyButton.sendAction(copyButton.action, to: copyButton.target)
        #expect(NSPasteboard.general.string(forType: .string) == "def add(a, b):\n    return a + b")
        #expect(f.window.firstResponder === f.view)
        let fenceOffset = try offset("```python", in: source)
        #expect(try fragment(f.view, at: fenceOffset).replacement == .zero)
        #expect(f.view.undoManager?.canUndo == false)

        // 切入源码模式后复制按钮卸载
        f.view.setSourceMode(true)
        f.layoutHost()
        #expect(f.view.codeCopyButtons.isEmpty)
        await f.close()
    }

    @Test func readingAndEditingCodeBlockHeightsAndGapsMatchWithinTwoPoints() async throws {
        let source = """
        # Code Comparison

        ```rust
        fn greet(name: &str) -> String {
            format!("hello {}", name)
        }
        ```

        Middle paragraph.

        ```
        plain fenced block
        second line
        ```

        Parking
        """
        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        try await ready(editing)
        editing.view.setSelectedRange(NSRange(location: try offset("Parking", in: source), length: 0))
        editing.layoutHost()
        try await reading.start()

        let markers = ["fn greet", "format!", "Middle paragraph.", "plain fenced block", "second line"]
        var prev: (CGRect, CGRect)?
        for marker in markers {
            let srcOff = try offset(marker, in: source)
            let editFrag = try fragment(editing.view, at: srcOff)
            let readDisp = reading.coordinator.displayPosition(source: srcOff)
            let readFrag = try fragment(reading.view, at: readDisp)
            #expect(abs(editFrag.layoutFragmentFrame.height - readFrag.layoutFragmentFrame.height) <= 2.0,
                    "高度差超限 \(marker): edit=\(editFrag.layoutFragmentFrame.height) read=\(readFrag.layoutFragmentFrame.height)")
            if let prev {
                let editGap = editFrag.layoutFragmentFrame.minY - prev.0.maxY
                let readGap = readFrag.layoutFragmentFrame.minY - prev.1.maxY
                #expect(abs(editGap - readGap) <= 2.0, "块距差超限 \(marker): edit=\(editGap) read=\(readGap)")
            }
            prev = (editFrag.layoutFragmentFrame, readFrag.layoutFragmentFrame)
        }
        // 双态均挂载复制按钮且语言顶栏一致
        let rustEdit = try fragment(editing.view, at: try offset("fn greet", in: source))
        let rustRead = try fragment(reading.view, at: reading.coordinator.displayPosition(source: try offset("fn greet", in: source)))
        #expect(rustEdit.codeBlockCardStyle && rustRead.codeBlockCardStyle)
        #expect(rustEdit.codeBlockLanguage == "rust" && rustRead.codeBlockLanguage == "rust")
        #expect(editing.view.codeCopyButtons.count == 2)
        #expect(reading.view.codeCopyButtons.count == 2)

        await reading.close()
        await editing.close()
    }

    // MARK: - A4：上下方向键平滑进出与精简块级编辑按钮回归

    @Test func verticalArrowNavigationSmoothlyEntersAndExitsCodeBlocks() async throws {
        let source = "Above line\n```swift\nfirst line\nsecond line\n```\nBelow line\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)

        let above = try offset("Above line", in: source)
        let fence = try offset("```swift", in: source)
        let first = try offset("first line", in: source)
        let second = try offset("second line", in: source)
        let below = try offset("Below line", in: source)

        // 上方行按 ↓ -> 越过隐藏开围栏直接落入首行
        f.view.setSelectedRange(NSRange(location: above, length: 0))
        f.view.moveDown(nil)
        #expect(f.view.selectedRange().location == first)
        #expect(try fragment(f.view, at: fence).replacement == .zero)

        // 首行按 ↑ -> 越过隐藏开围栏直接落回上方行
        f.view.moveUp(nil)
        #expect(f.view.selectedRange().location == above)
        #expect(try fragment(f.view, at: fence).replacement == .zero)

        // 末行按 ↓ -> 越过隐藏闭围栏直接落到下方行
        f.view.setSelectedRange(NSRange(location: second, length: 0))
        f.view.moveDown(nil)
        #expect(f.view.selectedRange().location == below)
        #expect(try fragment(f.view, at: fence).replacement == .zero)

        // 下方行按 ↑ -> 越过隐藏闭围栏直接落入末行
        f.view.moveUp(nil)
        #expect(f.view.selectedRange().location == second)
        #expect(try fragment(f.view, at: fence).replacement == .zero)
        await f.close()
    }

    @Test func verticalArrowNavigationEntersVisualTablesAndSkipsInSourceMode() async throws {
        let source = "Before table\n| H1 | H2 |\n| --- | --- |\n| r1c1 | r1c2 |\n| r2c1 | r2c2 |\n\nAfter table\n"
        let f = try M15Tests.TableFixture(source)
        try await f.ready()

        let before = try offset("Before table", in: source)
        let after = try offset("After table", in: source)

        // 上方行按 ↓ 直接激活表头首格 (0, 0)
        f.window.makeFirstResponder(f.view)
        f.view.setSelectedRange(NSRange(location: before, length: 0))
        f.view.moveDown(nil)
        #expect(f.view.tableEditor.isActive)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 0, column: 0))
        #expect(f.window.firstResponder === f.view.tableEditor.cellEditor)

        // 退出后从下方相邻空行按 ↑ 直接激活末行首格 (2, 0)
        let afterBlank = try offset("\n\nAfter table", in: source) + 1
        f.view.tableEditor.endSession(commit: true, moveCaretTo: after, restoreFocus: true)
        f.layoutHost()
        #expect(!f.view.tableEditor.isActive)
        f.view.setSelectedRange(NSRange(location: after, length: 0))
        f.view.moveUp(nil)
        #expect(f.view.selectedRange().location == afterBlank)
        f.view.moveUp(nil)
        #expect(f.view.tableEditor.isActive)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 2, column: 0))
        #expect(f.window.firstResponder === f.view.tableEditor.cellEditor)

        // 源码模式下上下键按普通源码行移动，不激活表格编辑器
        f.view.setSourceMode(true)
        f.layoutHost()
        f.view.setSelectedRange(NSRange(location: before, length: 0))
        f.view.moveDown(nil)
        #expect(!f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === f.view)
        await f.close()
    }

    @Test func diagramAndTableRemoveRedundantEditSourceButtons() async throws {
        // 1. DiagramView 不再存在悬停 Edit Source 按钮，保留 Focus，双击空白区可展开源码
        let diagramSource = "Top\n\n```mermaid\nflowchart LR\n    A[Start] --> B[End]\n```\n\nBottom\n"
        let df = try EditingTests.Fixture(diagramSource)
        try await ready(df)
        let block = try #require(df.view.blocks.first)
        let diagram = try #require(df.view.diagramViews[block.ordinal])
        let fakeEnter = try #require(NSEvent.enterExitEvent(
            with: .mouseEntered, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: df.window.windowNumber, context: nil, eventNumber: 0,
            trackingNumber: 0, userData: nil
        ))
        diagram.mouseEntered(with: fakeEnter)
        let buttons = diagram.subviews.compactMap { $0 as? NSButton }
        #expect(buttons.contains { $0.title == L10n.string("Focus") && !$0.isHidden })
        #expect(buttons.allSatisfy { $0.title != L10n.string("Edit Source") })

        // 双击 DiagramView 空白区触发 onEditSource 展开源码
        let blankPointInDiagram = CGPoint(x: 2, y: 2)
        let blankInWindow = diagram.convert(blankPointInDiagram, to: nil)
        let dblClick = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: blankInWindow, modifierFlags: [], timestamp: 0,
            windowNumber: df.window.windowNumber, context: nil, eventNumber: 1, clickCount: 2, pressure: 1
        ))
        diagram.mouseDown(with: dblClick)
        #expect(df.view.expanded == [block.ordinal])
        await df.close()

        // 2. TableActionBar 与右键菜单不再包含 Edit Source，保留全部 9 项行列/对齐操作
        let tableSource = "| A | B |\n| --- | --- |\n| 1 | 2 |\n"
        let tf = try M15Tests.TableFixture(tableSource)
        try await tf.ready()
        let media = try tf.firstTableMedia()
        try tf.clickCell(media: media, row: 1, column: 0)
        #expect(TableAction.allCases.count == 9)
        for action in TableAction.allCases {
            #expect(tf.view.tableEditor.actionBar.button(for: action) != nil)
        }
        let barButtons = tf.view.tableEditor.actionBar.barContentView.subviews.compactMap { $0 as? NSButton }
        #expect(barButtons.count == 9)
        #expect(barButtons.allSatisfy { $0.toolTip != L10n.string("Edit Source") && $0.title != L10n.string("Source") })
        let ctxMenu = try #require(tf.view.tableEditor.makeContextMenu(for: media, row: 1, column: 0))
        #expect(ctxMenu.items.allSatisfy { $0.title != L10n.string("Edit Source") })
        #expect(ctxMenu.items.contains { $0.title == L10n.string("Insert Row Below") })
        #expect(ctxMenu.items.contains { $0.title == L10n.string("Align Center") })
        await tf.close()
    }
}
