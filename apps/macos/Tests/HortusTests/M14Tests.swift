import AppKit
import CoreText
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M14Tests {
    @MainActor final class EditingMathFixture {
        let directory: URL
        let vault: URL
        let core: WorkspaceCore
        let document: NoteDocument
        let scroll: DiagramScrollView
        let view: DiagramTextView
        let window: NSWindow
        let path: String
        let coordinator = NoteText.EditorCoordinator()
        let service = DiagramService()
        let mathService: MathService

        init(_ source: String, path: String = "note.md", fontSize: Double = 15,
             width: CGFloat = 760, height: CGFloat = 540,
             mathService: MathService = MathTests.service()) throws {
            self.mathService = mathService
            self.path = path
            directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            vault = directory.appendingPathComponent("vault")
            try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
            let url = vault.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(source.utf8).write(to: url)
            core = try WorkspaceCore.inDirectories(
                config: directory.appendingPathComponent("config").path,
                cache: directory.appendingPathComponent("cache").path
            )
            let session = try core.openDocument(vault: vault.path, path: path)
            document = NoteDocument(
                io: DocumentIO(session: session, url: url),
                initial: try session.initial(),
                prepareSourceStyles: true
            )
            scroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: width, height: height))
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            view = DiagramTextView(diagramLayout: true)
            view.frame = scroll.bounds
            view.allowsUndo = true
            view.isRichText = false
            view.isVerticallyResizable = true
            view.isHorizontallyResizable = false
            view.textContainer?.widthTracksTextView = true
            view.textContainer?.lineFragmentPadding = 0
            view.autoresizingMask = [.width]
            view.textContainerInset = NSSize(width: 30, height: 24)
            view.minimumDocumentHeightForTesting = 0
            window = NSWindow(contentRect: scroll.frame, styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = scroll
            scroll.documentView = view
            scroll.layoutSubtreeIfNeeded()
            window.makeKeyAndOrderFront(nil)
            window.orderFrontRegardless()
            window.makeKey()
            window.makeFirstResponder(view)
            window.contentView?.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            coordinator.view = view
            view.editingCoordinator = coordinator
            coordinator.update(NoteText(
                text: source,
                path: path,
                vault: vault.path,
                fontSize: fontSize,
                service: service,
                core: core,
                document: document,
                remember: { _, _ in },
                mathService: mathService
            ))
        }

        func update(fontSize: Double) {
            coordinator.update(NoteText(
                text: view.string,
                path: path,
                vault: vault.path,
                fontSize: fontSize,
                service: service,
                core: core,
                document: document,
                remember: { _, _ in },
                mathService: mathService
            ))
        }

        func layoutHost() {
            if window.isMiniaturized { window.deminiaturize(nil) }
            if !window.isVisible || !window.isKeyWindow {
                window.makeKeyAndOrderFront(nil)
                window.orderFrontRegardless()
                window.makeKey()
            }
            window.contentView?.layoutSubtreeIfNeeded()
            scroll.layoutSubtreeIfNeeded()
            if view.sourceUTF16Length < 65_536,
               let manager = view.textLayoutManager,
               let content = manager.textContentManager {
                manager.ensureLayout(for: content.documentRange)
            }
            for _ in 0..<2 {
                view.textLayoutManager?.textViewportLayoutController.layoutViewport()
                view.needsLayout = true
                view.layoutSubtreeIfNeeded()
            }
            window.display()
        }

        func ready() async throws {
            for _ in 0..<600 {
                layoutHost()
                if !view.diagramPending && !coordinator.styling.pending && view.isEditable
                    && view.layoutRenderCount > 0 && coordinator.styling.applications > 0 {
                    return
                }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("编辑态公式宿主等待就绪超时")
        }

        func waitUntil(_ predicate: () -> Bool) async throws {
            for _ in 0..<500 {
                layoutHost()
                if predicate() { return }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待条件满足超时")
        }

        func paragraphAttributedString(forLineContaining needle: String) throws -> NSAttributedString {
            let source = view.string as NSString
            let found = source.range(of: needle)
            try #require(found.location != NSNotFound, "未找到目标片段: \(needle)")
            let line = source.lineRange(for: NSRange(location: found.location, length: 0))
            let storage = try #require(view.diagramStorage)
            let paragraph = try #require(storage.textContentStorage(storage, textParagraphWith: line))
            return paragraph.attributedString
        }

        func visibleText(_ attributed: NSAttributedString) -> String {
            attributed.string
                .replacingOccurrences(of: "\u{2060}", with: "")
                .trimmingCharacters(in: .newlines)
        }

        func close() async {
            _ = await document.prepareToClose()
            coordinator.detach()
            document.onReload = nil
            view.delegate = nil
            view.textStorage?.delegate = nil
            view.enclosingScrollView?.isFindBarVisible = false
            window.makeFirstResponder(nil)
            window.contentView = nil
            window.resignKey()
            window.resignMain()
            window.orderOut(nil)
            window.close()
            try? FileManager.default.removeItem(at: directory)
        }
    }

    // MARK: - A1：编辑态行内公式原地渲染与交互闭环

    @Test func inlineMathRendersWithMixedMarkdownAndKeepsStrictUTF16Length() async throws {
        let source = """
        # 标题公式 $E = mc^2$
        正文含多个公式 $a_1 * b_1$ 与 $\\frac{x^2 + 1}{y_0}$ 和 **加粗**、*斜体*、[[目标|别名]]、[链接](https://example.org)。
        - 列表公式 $\\sum_{i=1}^n i = \\frac{n(n+1)}{2}$ 与说明文字
        > 引用公式 $\\alpha_1 + \\beta_2 = \\gamma_3$
        空公式保留：$$ 与 $ $。
        尾行光标停靠点
        """
        let f = try EditingMathFixture(source)
        try await f.ready()
        let ns = source as NSString

        // 将光标停在尾行，使前面的全部公式行处于非活动实时预览态。
        f.view.setSelectedRange(NSRange(location: ns.range(of: "尾行光标停靠点").location, length: 0))
        f.layoutHost()

        // 1. 全部非空行内公式均渲染真实 KaTeX 矢量字形。
        let attachments = f.view.inlineMath.values.sorted { $0.item.range.location < $1.item.range.location }
        #expect(attachments.count == 5)
        for att in attachments {
            let math = try #require(att.item.prepared.math)
            #expect(math.glyphCount > 0)
            #expect(math.unresolvedGlyphCount == 0)
        }
        // 标题内公式按标题倍率放大。
        #expect(attachments[0].naturalSize.height > attachments[1].naturalSize.height)
        // 已挂载真实 InlineMathView 到视口中。
        #expect(f.view.inlineMathViews.count == 5)

        // 2. 每一行投影 UTF-16 长度严格等于原源码长度。
        let storage = try #require(f.view.diagramStorage)
        var lineStart = 0
        while lineStart < ns.length {
            let line = ns.lineRange(for: NSRange(location: lineStart, length: 0))
            if let paragraph = storage.textContentStorage(storage, textParagraphWith: line) {
                #expect(paragraph.attributedString.length == line.length)
            }
            lineStart = NSMaxRange(line)
        }

        // 3. 混排正文行：公式替换为一个 U+FFFC 附件，**、*、[[|]]、[text](url) 隐藏正常。
        let mixed = try f.paragraphAttributedString(forLineContaining: "$a_1 * b_1$")
        #expect(f.visibleText(mixed) == "正文含多个公式 \u{FFFC} 与 \u{FFFC} 和 加粗、斜体、别名、链接。")
        var foundAttachments = 0
        mixed.enumerateAttribute(.attachment, in: NSRange(location: 0, length: mixed.length)) { value, range, _ in
            if value is InlineMathAttachment {
                #expect(range.length == 1)
                foundAttachments += 1
            }
        }
        #expect(foundAttachments == 2)

        // 4. 列表、标题、引用行均包含附件投影且保留结构前缀。
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "# 标题公式")) == "标题公式 \u{FFFC}")
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "- 列表公式")) == "• 列表公式 \u{FFFC} 与说明文字")
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "> 引用公式")) == "引用公式 \u{FFFC}")

        // 5. 空公式 $$ 与 $ $ 保持原样不误隐藏。
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "空公式保留")) == "空公式保留：$$ 与 $ $。")

        await f.close()
    }

    @Test func inlineMathClickWideClickArrowMoveFindAndSyntaxFallbackWork() async throws {
        let wideLatex = Array(repeating: "x_i", count: 80).joined(separator: "+")
        let source = """
        首行停靠
        含分数 $\\frac{a+b}{c+d}$ 文本
        超宽公式 $\(wideLatex)$ 结束
        语法错误 $\\unknowncmd$ 提示
        尾行停靠
        """
        let f = try EditingMathFixture(source)
        try await f.ready()
        let ns = source as NSString

        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()

        // 1. 语法错误公式生成原生回退盒子与 toolTip，不崩溃。
        let errorAtt = try #require(f.view.inlineMath.values.first { $0.item.prepared.block.latex == "\\unknowncmd" })
        #expect(errorAtt.item.prepared.math == nil)
        #expect(errorAtt.item.prepared.reason?.contains("unknowncmd") == true)
        #expect(!errorAtt.item.prepared.fallbackLines.isEmpty)
        #expect(f.view.formulaTooltips.values.contains { $0.contains("unknowncmd") })

        // 2. 点击非活动普通行内公式（模拟定位命中）展开原始 $...$ 源码，移出恢复渲染。
        let fracRange = ns.range(of: "$\\frac{a+b}{c+d}$")
        let fracScreen = f.view.firstRect(forCharacterRange: NSRange(location: fracRange.location, length: 1), actualRange: nil)
        #expect(!fracScreen.isEmpty)
        let fracWinPt = f.window.convertPoint(fromScreen: CGPoint(x: fracScreen.midX, y: fracScreen.midY))
        let fracLocalPt = f.view.convert(fracWinPt, from: nil)
        let hitPos = f.view.characterIndexForInsertion(at: fracLocalPt)
        #expect(hitPos >= fracRange.location && hitPos <= NSMaxRange(fracRange))
        f.view.setSelectedRange(NSRange(location: hitPos, length: 0))
        f.layoutHost()
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "\\frac{a+b}{c+d}")) == "含分数 $\\frac{a+b}{c+d}$ 文本")

        // 光标移回首行，恢复原生矢量渲染。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "\\frac{a+b}{c+d}")) == "含分数 \u{FFFC} 文本")

        // 3. 点击超宽带横向滚动条的 InlineMathView -> 立即展开源码且光标落入公式内。
        let wideView = try #require(f.view.inlineMathViews.first { $0.attachment.wide })
        #expect(wideView.scroll.hasHorizontalScroller)
        let wideDocView = try #require(wideView.scroll.documentView)
        let wideClick = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: f.window.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        wideDocView.mouseDown(with: wideClick)
        f.layoutHost()
        let wideRange = ns.range(of: "$\(wideLatex)$")
        #expect(NSLocationInRange(f.view.selectedRange().location, wideRange))
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: wideLatex)).contains("$\(wideLatex)$"))

        // 4. 光标左右键移入/移出公式行。
        let line0End = ns.range(of: "首行停靠").length
        f.view.setSelectedRange(NSRange(location: line0End, length: 0))
        f.layoutHost()
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "\\frac{a+b}{c+d}")) == "含分数 \u{FFFC} 文本")
        f.view.moveRight(nil)
        f.layoutHost()
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "\\frac{a+b}{c+d}")) == "含分数 $\\frac{a+b}{c+d}$ 文本")
        f.view.moveLeft(nil)
        f.layoutHost()
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "\\frac{a+b}{c+d}")) == "含分数 \u{FFFC} 文本")

        // 5. ⌘F 搜索命中公式内 LaTeX 关键词 \frac -> 自动展开该行并精准选中 \frac。
        func findAction(_ action: NSTextFinder.Action) {
            let item = NSMenuItem()
            item.tag = action.rawValue
            f.view.performFindPanelAction(item)
        }
        func textFields(in view: NSView) -> [NSTextField] {
            (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap { textFields(in: $0) }
        }
        findAction(.showFindInterface)
        let findBar = try #require(f.view.enclosingScrollView?.findBarView)
        let searchField = try #require(textFields(in: findBar).first { $0.isEditable })
        searchField.stringValue = "\\frac"
        if let action = searchField.action {
            NSApp.sendAction(action, to: searchField.target, from: searchField)
        }
        findAction(.nextMatch)
        f.layoutHost()
        #expect(f.view.selectedRange() == ns.range(of: "\\frac"))
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "\\frac{a+b}{c+d}")) == "含分数 $\\frac{a+b}{c+d}$ 文本")

        await f.close()
    }

    @Test func copyUndoIMEAndOffsetShiftingPreserveEditSafety() async throws {
        let source = "顶行\n公式行 $x^2 + y^2 = z^2$ 结尾\n第二公式 $a + b$ 行\n"
        let f = try EditingMathFixture(source)
        try await f.ready()
        let ns = source as NSString

        // 1. 切行零污染 UndoManager 与脏状态。
        #expect(f.view.undoManager?.canUndo != true)
        #expect(!f.document.dirty)
        f.view.setSelectedRange(NSRange(location: ns.range(of: "公式行").location, length: 0))
        f.view.setSelectedRange(NSRange(location: ns.range(of: "第二公式").location, length: 0))
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        #expect(f.view.undoManager?.canUndo != true)
        #expect(!f.document.dirty)

        // 2. 跨行选区 ⌘C 复制纯 Markdown 源码（不含 U+FFFC / U+2060）。
        let selection = NSRange(location: 0, length: ns.length)
        f.view.setSelectedRange(selection)
        f.layoutHost()
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        board.declareTypes(f.view.writablePasteboardTypes, owner: nil)
        #expect(f.view.writeSelection(to: board, types: f.view.writablePasteboardTypes))
        let copied = try #require(board.string(forType: .string))
        #expect(copied == source)
        #expect(!copied.contains("\u{FFFC}"))
        #expect(!copied.contains("\u{2060}"))

        // 3. 编辑公式前文后，150 ms 防抖窗口内偏移立即同步平移、无错挂；与编辑相交的公式立即移出投影。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        let beforeFormulaLoc = try #require(f.view.inlineMath.values.first { $0.item.prepared.block.latex == "x^2 + y^2 = z^2" }?.item.range.location)
        let prefix = "新增前文"
        let delta = (prefix as NSString).length
        f.view.insertText(prefix, replacementRange: NSRange(location: 0, length: 0))
        // 在防抖后台重扫完成之前，立即可验证偏移已平移且字典键与 item.range.location 对齐。
        let shiftedAtt = try #require(f.view.inlineMath[beforeFormulaLoc + delta])
        #expect(shiftedAtt.item.range.location == beforeFormulaLoc + delta)
        #expect(f.view.inlineMath[beforeFormulaLoc] == nil)

        // 直接替换第二公式内部字符，验证相交公式立即移出投影。
        let secondLoc = try #require(f.view.inlineMath.values.first { $0.item.prepared.block.latex == "a + b" }?.item.range.location)
        f.view.insertText("c", replacementRange: NSRange(location: secondLoc + 1, length: 1))
        #expect(f.view.inlineMath[secondLoc] == nil)
        try await f.ready()

        // 4. 中文 IME 组合输入期间冻结刷新不破坏 markedRange()。
        let bodyPos = (f.view.string as NSString).range(of: "公式行").location
        f.view.setSelectedRange(NSRange(location: bodyPos, length: 0))
        f.layoutHost()
        let invalidationsBefore = f.view.livePreviewInvalidationCount
        f.view.setMarkedText("ceshi", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(f.view.hasMarkedText())
        #expect(f.view.markedRange().length == 5)
        #expect(f.view.livePreviewInvalidationCount == invalidationsBefore)
        f.view.insertText("测试", replacementRange: NSRange(location: NSNotFound, length: 0))
        try await f.ready()
        #expect(!f.view.hasMarkedText())
        #expect(f.view.string.contains("测试公式行"))

        // 5. 删光全部 $ 后清空所有编辑态公式视图与附件。
        let fullLen = (f.view.string as NSString).length
        f.view.insertText("纯文本无公式\n", replacementRange: NSRange(location: 0, length: fullLen))
        try await f.ready()
        #expect(f.view.inlineMath.isEmpty)
        #expect(f.view.inlineMathViews.isEmpty)
        #expect(f.view.mathViews.isEmpty)

        await f.close()
    }

    @Test func mermaidFilesSkipMathRendering() async throws {
        let source = "flowchart TB\nA[$x^2$] --> B[$$y^2$$]\n"
        let f = try EditingMathFixture(source, path: "chart.mmd")
        try await f.ready()
        #expect(f.view.inlineMath.isEmpty)
        #expect(f.view.mathViews.isEmpty)
        #expect(f.view.editingMathBlocks.isEmpty)
        await f.close()
    }

    // MARK: - A2：编辑态块级公式折叠、展开实时预览、混排保护、表格公式与视口防跳动

    @Test func blockMathCollapseExpandLivePreviewAndInlineDisplayMix() async throws {
        let source = """
        顶行停靠点

        $$
        \\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}
        $$

        $$a^2 + b^2 = c^2$$

        > $$
        > \\nabla \\cdot \\mathbf{E} = \\frac{\\rho}{\\varepsilon_0}
        > $$

        - $$y = mx + b$$

        前文 $$x^2 + 1$$ 后文

        | 公式列 | 说明 |
        | --- | --- |
        | $\\frac{1}{2}$ | 单元格行内公式 |

        尾行停靠点
        """
        let f = try EditingMathFixture(source)
        try await f.ready()
        let ns = source as NSString

        // 光标停在顶行，全部块级公式与表格处于非活动折叠态。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()

        // 1. 四个独立块级公式（多行、单行、引用内多行、列表内单行）均折叠为 MathBlockView。
        #expect(f.view.editingMathBlocks.count == 4)
        #expect(f.view.mathViews.count == 4)
        #expect(f.view.expandedMath.isEmpty)
        for mathView in f.view.mathViews {
            let math = try #require(mathView.item.prepared.math)
            #expect(math.glyphCount > 0)
            #expect(!mathView.isHidden)
        }
        // 所有独立块级公式的 paragraphRange 均纳入 diagramStorage.diagrams。
        let diagramRanges = try #require(f.view.diagramStorage?.diagrams)
        for block in f.view.editingMathBlocks {
            #expect(diagramRanges.contains(block.paragraphRange))
        }
        // 引用内块级公式保留引用竖条，列表内块级公式保留 "• " 前缀。
        let quotedMath = try #require(f.view.mathViews.first { $0.item.prepared.block.latex.contains("\\nabla") })
        #expect(quotedMath.quote)
        let listMath = try #require(f.view.mathViews.first { $0.item.prepared.block.latex.contains("mx + b") })
        #expect(listMath.containerPrefix?.string.trimmingCharacters(in: .whitespaces) == "•")

        // 2. 同行混排 `前文 $$x^2 + 1$$ 后文` 绝不隐藏前文/后文，非活动态按行内附件原地渲染且保留 .display 样式。
        let mixedAtt = try #require(f.view.inlineMath.values.first { $0.item.prepared.block.latex == "x^2 + 1" })
        #expect(mixedAtt.item.prepared.block.style == .display)
        #expect(mixedAtt.item.prepared.math?.glyphCount ?? 0 > 0)
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "前文 $$x^2 + 1$$ 后文")) == "前文 \u{FFFC} 后文")

        // 光标进入混排行 -> 展开完整原始源码。
        f.view.setSelectedRange(NSRange(location: ns.range(of: "前文 $$x^2 + 1$$ 后文").location + 1, length: 0))
        f.layoutHost()
        #expect(f.visibleText(try f.paragraphAttributedString(forLineContaining: "前文 $$x^2 + 1$$ 后文")) == "前文 $$x^2 + 1$$ 后文")
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()

        // 3. 编辑态 GFM 表格单元格内公式同步渲染。
        let tableMedia = try #require(f.view.mediaBlocks.first { !$0.prepared.block.columns.isEmpty })
        let tableFormulas = tableMedia.prepared.math.flatMap { $0 }
        #expect(tableFormulas.count == 1)
        let tablePrepared = try #require(tableFormulas.first?.math)
        #expect(tablePrepared.glyphCount > 0)

        // 4. characterLineRect 对折叠块级公式内部偏移回退至块首段。
        let firstBlock = try #require(f.view.editingMathBlocks.first)
        let headRect = try #require(f.view.characterLineRect(at: firstBlock.paragraphRange.location, ensureLayout: true))
        let innerRect = try #require(f.view.characterLineRect(at: firstBlock.range.location + 5, ensureLayout: true))
        #expect(abs(headRect.minY - innerRect.minY) < 0.5)

        // 5. 点击折叠态多行 MathBlockView -> 聚焦编辑器、光标落入源码内部、移出 diagrams、块尾段下方展示实时预览。
        let multiView = try #require(f.view.mathViews.first)
        let clickEvent = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: f.window.windowNumber, context: nil, eventNumber: 10, clickCount: 1, pressure: 1
        ))
        multiView.mouseDown(with: clickEvent)
        f.layoutHost()

        #expect(f.window.firstResponder === f.view)
        #expect(NSLocationInRange(f.view.selectedRange().location, firstBlock.range))
        #expect(f.view.expandedMath.contains(firstBlock.item.identity))
        #expect(!(f.view.diagramStorage?.diagrams.contains(firstBlock.paragraphRange) ?? true))
        let manager = try #require(f.view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        let tailLoc = try #require(content.location(content.documentRange.location, offsetBy: firstBlock.tailStart))
        let tailFragment = try #require(manager.textLayoutFragment(for: tailLoc) as? NoteLayoutFragment)
        #expect(abs(tailFragment.previewHeight - (multiView.preferredSize.height + 12)) < 0.5)
        #expect(!multiView.isHidden)
        #expect(multiView.frame.minY > tailFragment.layoutFragmentFrame.minY + f.view.textContainerInset.height)

        // 6. 点击展开态下方实时预览区不误触发折叠。
        let caretBeforePreviewClick = f.view.selectedRange()
        multiView.mouseDown(with: clickEvent)
        f.layoutHost()
        #expect(f.view.expandedMath.contains(firstBlock.item.identity))
        #expect(f.view.selectedRange() == caretBeforePreviewClick)

        // 7. 展开态修改 LaTeX 经防抖后下方实时预览同步更新。
        let oldPi = (f.view.string as NSString).range(of: "\\sqrt{\\pi}")
        try #require(oldPi.location != NSNotFound)
        f.view.setSelectedRange(oldPi)
        f.view.insertText("\\sqrt{2\\pi}", replacementRange: oldPi)
        try await f.waitUntil {
            !f.view.diagramPending
                && f.view.mathViews.contains { $0.item.prepared.block.latex.contains("\\sqrt{2\\pi}") }
        }
        let updatedView = try #require(f.view.mathViews.first { $0.item.prepared.block.latex.contains("\\sqrt{2\\pi}") })
        #expect(updatedView.item.prepared.math?.glyphCount ?? 0 > 0)
        #expect(!updatedView.isHidden)
        #expect(f.view.expandedMath.contains(updatedView.item.identity))

        // 8. 光标移出块后自动收起源码恢复折叠态单视图渲染。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(f.view.expandedMath.isEmpty)
        let updatedBlock = try #require(f.view.editingMathBlocks.first)
        #expect(f.view.diagramStorage?.diagrams.contains(updatedBlock.paragraphRange) == true)
        let collapsedHeadLoc = try #require(content.location(content.documentRange.location, offsetBy: updatedBlock.paragraphRange.location))
        let collapsedFragment = try #require(manager.textLayoutFragment(for: collapsedHeadLoc) as? NoteLayoutFragment)
        #expect(collapsedFragment.replacement == updatedView.preferredSize)
        #expect(collapsedFragment.previewHeight == 0)

        // 9. 引用内多行块级公式展开后，所有行（含首尾 `> $$`）均完整展示原始源码。
        let quoteBlock = try #require(f.view.editingMathBlocks.first { $0.isQuote })
        let quoteMiddle = (f.view.string as NSString).range(of: "\\nabla")
        try #require(quoteMiddle.location != NSNotFound)
        f.view.setSelectedRange(NSRange(location: quoteMiddle.location, length: 0))
        f.layoutHost()
        #expect(f.view.expandedMath.contains(quoteBlock.item.identity))
        let quoteHeadLine = (f.view.string as NSString).lineRange(for: NSRange(location: quoteBlock.paragraphRange.location, length: 0))
        let quoteHeadPara = try #require(f.view.diagramStorage?.textContentStorage(f.view.diagramStorage!, textParagraphWith: quoteHeadLine))
        #expect(f.visibleText(quoteHeadPara.attributedString) == "> $$")

        // 10. ⌘F 搜索命中折叠态块级公式内部关键词 `\sqrt{2\pi}` -> 自动展开并精准选中。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(f.view.expandedMath.isEmpty)
        func findAction(_ action: NSTextFinder.Action) {
            let item = NSMenuItem()
            item.tag = action.rawValue
            f.view.performFindPanelAction(item)
        }
        func textFields(in view: NSView) -> [NSTextField] {
            (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap { textFields(in: $0) }
        }
        findAction(.showFindInterface)
        let findBar = try #require(f.view.enclosingScrollView?.findBarView)
        let searchField = try #require(textFields(in: findBar).first { $0.isEditable })
        searchField.stringValue = "\\sqrt{2\\pi}"
        if let action = searchField.action {
            NSApp.sendAction(action, to: searchField.target, from: searchField)
        }
        findAction(.nextMatch)
        f.layoutHost()
        #expect(f.view.selectedRange() == (f.view.string as NSString).range(of: "\\sqrt{2\\pi}"))
        #expect(f.view.expandedMath.contains(updatedBlock.item.identity))

        // 11. 编辑折叠态块级公式前文 -> 150ms 防抖窗口内块偏移与 diagrams 立即平移；相交编辑立即移出投影。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        let blockBeforeShift = try #require(f.view.editingMathBlocks.first)
        let insertPrefix = "平移测试"
        let shiftDelta = (insertPrefix as NSString).length
        f.view.insertText(insertPrefix, replacementRange: NSRange(location: 0, length: 0))
        let blockAfterShift = try #require(f.view.editingMathBlocks.first)
        #expect(blockAfterShift.paragraphRange.location == blockBeforeShift.paragraphRange.location + shiftDelta)
        #expect(f.view.diagramStorage?.diagrams.contains(blockAfterShift.paragraphRange) == true)
        f.view.insertText("x", replacementRange: NSRange(location: blockAfterShift.range.location + 3, length: 1))
        #expect(!f.view.editingMathBlocks.contains { $0.item.identity == blockAfterShift.item.identity })
        try await f.ready()

        await f.close()
    }

    @Test func appearanceFontSizeAndScrollerStyleRefreshEditingMath() async throws {
        let wide = Array(repeating: "x", count: 100).joined(separator: "+")
        let source = "顶行\n短公式 $x^2$ 与超宽 $\(wide)$\n\n$$\(wide)$$\n"
        let f = try EditingMathFixture(source, fontSize: 15)
        f.view.enclosingScrollView?.scrollerStyle = .overlay
        f.view.appearance = NSAppearance(named: .aqua)
        try await f.ready()
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()

        // 1. 浅色 -> 深色外观切换：行内公式墨迹亮度反转。
        let shortAtt = try #require(f.view.inlineMath.values.first { $0.item.prepared.block.latex == "x^2" })
        func averageLuminance() throws -> Double {
            let mounted = try #require(f.view.inlineMathViews.first { $0.attachment.item.identity == shortAtt.item.identity })
            let bitmap = try #require(mounted.bitmapImageRepForCachingDisplay(in: mounted.bounds))
            mounted.effectiveAppearance.performAsCurrentDrawingAppearance {
                mounted.cacheDisplay(in: mounted.bounds, to: bitmap)
            }
            let values: [Double] = (0..<bitmap.pixelsHigh).flatMap { y in
                (0..<bitmap.pixelsWide).compactMap { x -> Double? in
                    guard let c = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB), c.alphaComponent > 0.7 else { return nil }
                    return Double(c.redComponent + c.greenComponent + c.blueComponent) / 3
                }
            }
            try #require(!values.isEmpty)
            return values.reduce(0, +) / Double(values.count)
        }
        let lightLum = try averageLuminance()
        f.view.appearance = NSAppearance(named: .darkAqua)
        f.coordinator.schedule(force: true)
        try await f.ready()
        let darkLum = try averageLuminance()
        #expect(lightLum < 0.5)
        #expect(darkLum > 0.5)

        // 2. 正文字号缩放 15 -> 20：行内与块级公式尺寸同步增大。
        let widthAt15 = shortAtt.naturalSize.width
        let blockHeightAt15 = try #require(f.view.mathViews.first).preferredSize.height
        f.update(fontSize: 20)
        try await f.ready()
        let attAt20 = try #require(f.view.inlineMath.values.first { $0.item.prepared.block.latex == "x^2" })
        let blockHeightAt20 = try #require(f.view.mathViews.first).preferredSize.height
        #expect(attAt20.naturalSize.width > widthAt15 * 1.2)
        #expect(blockHeightAt20 > blockHeightAt15 * 1.1)

        // 3. 滚动条样式 .overlay -> .legacy：超宽行内与块级公式高度同步增加滚动条高度。
        let thickness = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        f.view.enclosingScrollView?.scrollerStyle = .legacy
        NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
        try await f.ready()
        let wideInline = try #require(f.view.inlineMath.values.first { $0.wide })
        let wideBlock = try #require(f.view.mathViews.first)
        #expect(wideInline.bounds.height >= wideInline.naturalSize.height + thickness - 0.5)
        #expect(wideBlock.preferredSize.height >= wideBlock.item.prepared.math!.size.height + 2 * MathTypography.padding + thickness - 0.5)

        await f.close()
    }

    @Test func asyncPrecedingBlockMathInstallCompensatesViewportWithoutJump() async throws {
        var lines: [String] = ["# 长文档块级公式视口补偿", ""]
        for i in 1...12 {
            lines.append("上文段落 \(i)：为块级公式铺垫高度。")
            lines.append("")
        }
        for i in 1...5 {
            lines.append("$$")
            lines.append("\\begin{pmatrix} a_{\(i)} & b_{\(i)} \\\\ c_{\(i)} & d_{\(i)} \\end{pmatrix} = \\sum_{k=1}^{n} \\frac{x_k^{\(i)}}{k!}")
            lines.append("$$")
            lines.append("")
        }
        for i in 1...40 {
            lines.append("下文第 \(i) 段：用于验证前文块级公式异步安装完成后，视口按 M13b 机制静默补偿无明显跳动。")
            lines.append("")
        }
        let source = lines.joined(separator: "\n")
        let f = try EditingMathFixture(source, width: 820, height: 560)
        try await f.ready()

        let ns = source as NSString
        let targetRange = ns.range(of: "下文第 12 段")
        try #require(targetRange.location != NSNotFound)

        // 卸载既有块级公式模拟“前文尚未装入”，将目标行滚至距视口顶部 120 pt。
        f.view.setSelectedRange(NSRange(location: targetRange.location, length: 0))
        f.view.clearAttachedContent()
        f.layoutHost()

        let beforeRect = try #require(f.view.characterLineRect(at: targetRange.location, ensureLayout: true))
        let desiredOffset: CGFloat = 120
        f.scroll.contentView.scroll(to: CGPoint(x: 0, y: max(0, beforeRect.minY - desiredOffset)))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        f.layoutHost()
        f.coordinator.userDidInteract()

        let offsetBefore = try #require(f.view.viewportOffsetForCharacter(at: targetRange.location))
        #expect(abs(offsetBefore - desiredOffset) <= 2.0)

        // 触发异步 schedule() 装入前文 5 个块级公式，验证目标行相对视口偏移误差 <= 4 pt。
        f.coordinator.schedule(force: true)
        try await f.waitUntil { !f.view.diagramPending && f.view.mathViews.count == 5 }
        f.layoutHost()

        let afterRect = try #require(f.view.characterLineRect(at: targetRange.location, ensureLayout: true))
        let offsetAfter = afterRect.minY - f.view.visibleRect.minY
        #expect(abs(offsetAfter - offsetBefore) <= 4.0,
                "前文块级公式装入导致可视行跳动: before=\(offsetBefore), after=\(offsetAfter)")

        await f.close()
    }
}
