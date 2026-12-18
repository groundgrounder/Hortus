import AppKit
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct LivePreviewTests {
    private func ready(_ fixture: EditingTests.Fixture) async throws {
        try await fixture.ready()
        for _ in 0..<500 {
            if !fixture.coordinator.styling.pending {
                fixture.layoutHost()
                return
            }
            try await Task.sleep(for: .milliseconds(5))
        }
        Issue.record("样式更新超时")
    }

    private func paragraphAttributedString(in view: DiagramTextView, forLineContaining needle: String) throws -> NSAttributedString {
        let source = view.string as NSString
        let found = source.range(of: needle)
        try #require(found.location != NSNotFound, "未找到目标片段: \(needle)")
        let line = source.lineRange(for: NSRange(location: found.location, length: 0))
        let storage = try #require(view.diagramStorage)
        let paragraph = try #require(storage.textContentStorage(storage, textParagraphWith: line))
        return paragraph.attributedString
    }

    private func visibleText(_ attributed: NSAttributedString) -> String {
        attributed.string
            .replacingOccurrences(of: "\u{2060}", with: "")
            .trimmingCharacters(in: .newlines)
    }

    private func lineHeight(in view: DiagramTextView, at offset: Int) throws -> CGFloat {
        let manager = try #require(view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        let location = try #require(content.location(content.documentRange.location, offsetBy: offset))
        manager.ensureLayout(for: content.documentRange)
        let fragment = try #require(manager.textLayoutFragment(for: location))
        return fragment.layoutFragmentFrame.height
    }

    private func sendClick(
        to view: DiagramTextView,
        in window: NSWindow,
        at point: CGPoint,
        modifiers: NSEvent.ModifierFlags = [],
        timestamp: TimeInterval = 0,
        eventNumber: Int = 1
    ) throws {
        let down = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: point, modifierFlags: modifiers, timestamp: timestamp,
            windowNumber: window.windowNumber, context: nil, eventNumber: eventNumber, clickCount: 1, pressure: 1
        ))
        let before = view.suppressedSuperMouseDownCountForTesting
        view.suppressSuperMouseDownForTesting = true
        defer { view.suppressSuperMouseDownForTesting = false }
        view.mouseDown(with: down)
        #expect(view.suppressedSuperMouseDownCountForTesting == before,
                "sendClick 未命中自定义拦截，已阻止落入 NSTextView.mouseDown 模态死等 (point=\(point))")
    }

    // MARK: - A1：按行实时预览投影与白名单完整度

    @Test func whitelistProjectionHidesAndTransformsInactiveLinesWhileKeepingLengthsEqual() async throws {
        let source = """
        ---
        title: LivePreview
        ---
        # 一级标题
        ## 闭合标题 ##
        ###### 六级标题
        # 
        正文含 **加粗**、__双下划线__、*斜体*、_单下划线_、***粗斜体***、~~删除线~~、`行内代码`、``含 `反引号` 的代码`` 与 ==高亮==。
        链接：[公开链接](https://example.org/docs) 与 [相邻A](https://a.test)[相邻B](https://b.test)%%紧邻注释%%。
        双链：[[目标笔记]]、[[长目标路径|友好别名]]、[[含\\|转义|真别名]]、[[纯转义\\|无别名]] 与 [[空别名|]]。
        - 无序一
          * 缩进无序二
        + 无序三
        - [ ] 待办一
          * [x] 已完成二
        + [X] 大写已完成三
        1. 有序一
        2) 有序二
        > 引用正文

        > [!note] 自定义提示标题

        > [!warning]

        > [!tip]
        ---
        ***
        ___
        保留元素：#标签/嵌套、脚注[^fn1]、%%行内注释%%、<!--HTML注释-->、![图片](missing.png)、![[未解析嵌入]]。
        ```swift
        let x = "**代码内不隐藏**"
        ```
        [^fn1]: 脚注定义正文
        尾行光标停靠点
        """
        let f = try EditingTests.Fixture(source)
        try await ready(f)

        // 将光标停在最末行，确保前面的全部示例行都处于非活动状态。
        let ns = source as NSString
        let tail = ns.range(of: "尾行光标停靠点")
        f.view.setSelectedRange(NSRange(location: tail.location, length: 0))
        f.layoutHost()

        // 1. 等长不变量：每一行投影的 UTF-16 长度必须严格等于原始行长度。
        var lineStart = 0
        let storage = try #require(f.view.diagramStorage)
        while lineStart < ns.length {
            let line = ns.lineRange(for: NSRange(location: lineStart, length: 0))
            if let paragraph = storage.textContentStorage(storage, textParagraphWith: line) {
                #expect(paragraph.attributedString.length == line.length)
            }
            lineStart = NSMaxRange(line)
        }

        // 2. 标题隐藏 `# ` 与闭合 ` ##`，空白标题 `# ` 行高不坍缩。
        let h1 = try paragraphAttributedString(in: f.view, forLineContaining: "# 一级标题")
        #expect(visibleText(h1) == "一级标题")
        #expect((h1.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor) == NSColor.clear)
        #expect((h1.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)?.pointSize == 27)

        let h2 = try paragraphAttributedString(in: f.view, forLineContaining: "## 闭合标题 ##")
        #expect(visibleText(h2) == "闭合标题")

        let h6 = try paragraphAttributedString(in: f.view, forLineContaining: "###### 六级标题")
        #expect(visibleText(h6) == "六级标题")

        let blankHeadingRange = ns.range(of: "# \n")
        let blankHeadingHeight = try lineHeight(in: f.view, at: blankHeadingRange.location)
        #expect(blankHeadingHeight >= 24)

        // 3. 行内格式标记隐藏且保留语义样式。
        let inline = try paragraphAttributedString(in: f.view, forLineContaining: "**加粗**")
        #expect(visibleText(inline) == "正文含 加粗、双下划线、斜体、单下划线、粗斜体、删除线、行内代码、含 `反引号` 的代码 与 高亮。")
        let highlightPos = (inline.string as NSString).range(of: "高亮").location
        #expect(inline.attribute(.backgroundColor, at: highlightPos, effectiveRange: nil) == nil)
        #expect((inline.attribute(.inlinePill, at: highlightPos, effectiveRange: nil) as? Int) == InlinePillMask.highlight.rawValue)
        #expect(inline.attribute(.inlinePill, at: highlightPos - 1, effectiveRange: nil) == nil)
        #expect(inline.attribute(.backgroundColor, at: highlightPos - 1, effectiveRange: nil) == nil)

        // 4. 普通链接隐藏 `[` 与 `](url)`，相邻链接与紧邻注释不串扰。
        let links = try paragraphAttributedString(in: f.view, forLineContaining: "[公开链接]")
        #expect(visibleText(links) == "链接：公开链接 与 相邻A相邻B。")

        // 5. 双链隐藏 `[[`、`target|` 与 `]]`，正确处理 `\|` 转义，并保留 `1 << 18` 掩码供 ⌘+点击。
        let wikis = try paragraphAttributedString(in: f.view, forLineContaining: "[[长目标路径|友好别名]]")
        #expect(visibleText(wikis) == "双链：目标笔记、友好别名、真别名、纯转义\\|无别名 与 空别名。")
        let aliasRange = ns.range(of: "友好别名")
        #expect((f.coordinator.styling.mask(at: aliasRange.location) & (1 << 18)) != 0)

        // 6. 无序列表按层级转换为 `•`/`◦`/`▪` 并保留前导缩进，任务列表转换为 `☐`/`☑`，有序列表保持可见。
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "- 无序一")) == "• 无序一")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "  * 缩进无序二")) == "  ◦ 缩进无序二")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "+ 无序三")) == "• 无序三")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "- [ ] 待办一")) == "☐ 待办一")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "  * [x] 已完成二")) == "  ☑ 已完成二")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "+ [X] 大写已完成三")) == "☑ 大写已完成三")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "1. 有序一")) == "1. 有序一")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "2) 有序二")) == "2) 有序二")

        // 7. 引用与 Callout 标题。
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "> 引用正文")) == "引用正文")
        let customCallout = try paragraphAttributedString(in: f.view, forLineContaining: "> [!note] 自定义提示标题")
        #expect(visibleText(customCallout) == "自定义提示标题")
        let warningCallout = try paragraphAttributedString(in: f.view, forLineContaining: "> [!warning]")
        #expect(visibleText(warningCallout) == "Warning")
        let tipCallout = try paragraphAttributedString(in: f.view, forLineContaining: "> [!tip]")
        #expect(visibleText(tipCallout) == "Tip")

        // 8. 水平分隔线源码隐藏且行高不坍缩，渲染表面覆盖整行宽度。
        for rule in ["---\n***", "***\n___", "___\n保留"] {
            let loc = ns.range(of: rule).location
            let line = ns.lineRange(for: NSRange(location: loc, length: 0))
            let projected = try #require(storage.textContentStorage(storage, textParagraphWith: line)).attributedString
            #expect(visibleText(projected).isEmpty)
            #expect(try lineHeight(in: f.view, at: loc) >= 16)
            let manager = try #require(f.view.textLayoutManager)
            let content = try #require(manager.textContentManager)
            let textLoc = try #require(content.location(content.documentRange.location, offsetBy: loc))
            let fragment = try #require(manager.textLayoutFragment(for: textLoc) as? NoteLayoutFragment)
            #expect((fragment.sourceMask & 32768) != 0)
            #expect(fragment.renderingSurfaceBounds.width >= fragment.noticeWidth - 1)
        }

        // 9. 属性头、围栏与注释折叠，脚注用阅读态编号，媒体投影继续沿用既有路径。
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "title: LivePreview")) == "")
        let fmOpen = try #require(storage.textContentStorage(storage, textParagraphWith: ns.lineRange(for: NSRange(location: 0, length: 0)))).attributedString
        #expect(visibleText(fmOpen) == "")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "```swift")) == "")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "let x =")) == "let x = \"**代码内不隐藏**\"")
        let preservedLine = ns.lineRange(for: ns.range(of: "保留元素："))
        let styledPreserved = f.coordinator.styling.paragraph(
            try #require(f.view.textStorage?.attributedSubstring(from: preservedLine)),
            range: preservedLine,
            in: f.view
        )
        let livePreserved = LivePreviewProjection.project(
            styledPreserved,
            range: preservedLine,
            styling: f.coordinator.styling,
            fontSize: f.view.bodyFontSize,
            footnotes: f.view.editingTypography.footnotes
        )
        #expect(visibleText(livePreserved) == "保留元素：#标签/嵌套、脚注[1]、、、![图片](missing.png)、![[未解析嵌入]]。")
        // 含图片/嵌入的行在 DiagramContentStorage 中仍正常走现有 mediaProjection，不冲突。
        #expect(!f.view.mediaBlocks.isEmpty)
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "[^fn1]:")) == "[1] 脚注定义正文")

        // 10. 光标进入任意行立即展开源码，离开即恢复实时预览。
        let h1Loc = ns.range(of: "# 一级标题").location
        f.view.setSelectedRange(NSRange(location: h1Loc + 3, length: 0))
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "# 一级标题")) == "# 一级标题")
        let calloutLoc = ns.range(of: "> [!warning]").location
        f.view.setSelectedRange(NSRange(location: calloutLoc + 2, length: 0))
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "# 一级标题")) == "一级标题")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "> [!warning]")) == "> [!warning]")

        // 11. 选区末尾恰好落在下一行行首时，不误展开下一行。
        let firstHeadingLine = ns.lineRange(for: NSRange(location: h1Loc, length: 0))
        f.view.setSelectedRange(firstHeadingLine)
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "# 一级标题")) == "# 一级标题")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "## 闭合标题 ##")) == "闭合标题")

        await f.close()
    }

    @Test func mermaidFilesAreExemptFromLivePreviewHiding() async throws {
        let source = "flowchart TB\nA[**NotBold**] --> B[[Node]]\n"
        let f = try EditingTests.Fixture(source, path: "diagram.mmd")
        try await ready(f)
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        let secondLine = try paragraphAttributedString(in: f.view, forLineContaining: "A[**NotBold**]")
        #expect(visibleText(secondLine) == "A[**NotBold**] --> B[[Node]]")
        await f.close()
    }

    // MARK: - A2-①：鼠标点击非活动行正文文字后展开源码且光标落在正确位置

    @Test func clickingInactiveLineTextExpandsSourceAndPlacesCaretOnClickedBodyCharacter() async throws {
        let source = "# 顶行\n前缀 **目标文字** 后缀\n链接 [[超长目标笔记名称|短别名]] 结尾\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        // 光标停在顶行，第二行与第三行处于非活动实时预览态。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "**目标文字**")) == "前缀 目标文字 后缀")

        // 点击非活动行中“目标文字”的“文”字：验证 TextKit 2 命中非活动投影行后给出真实正文偏移，
        // 选区落点随即展开源码且光标准确停在该正文字符处。
        let targetChar = ns.range(of: "文")
        let screenRect = f.view.firstRect(forCharacterRange: targetChar, actualRange: nil)
        #expect(!screenRect.isEmpty)
        let windowPoint = f.window.convertPoint(fromScreen: CGPoint(x: screenRect.minX + 1, y: screenRect.midY))
        let localPoint = f.view.convert(windowPoint, from: nil)
        let hitIndex = f.view.characterIndexForInsertion(at: localPoint)
        #expect(hitIndex == targetChar.location || hitIndex == targetChar.location + 1)

        f.view.setSelectedRange(NSRange(location: hitIndex, length: 0))
        f.layoutHost()

        let caret = f.view.selectedRange().location
        #expect(caret == targetChar.location || caret == targetChar.location + 1)
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "**目标文字**")) == "前缀 **目标文字** 后缀")

        // 再点击第三行非活动双链别名里的“别”字。
        let aliasChar = ns.range(of: "别")
        let aliasRect = f.view.firstRect(forCharacterRange: aliasChar, actualRange: nil)
        #expect(!aliasRect.isEmpty)
        let aliasWinPt = f.window.convertPoint(fromScreen: CGPoint(x: aliasRect.minX + 1, y: aliasRect.midY))
        let aliasLocalPt = f.view.convert(aliasWinPt, from: nil)
        let aliasHit = f.view.characterIndexForInsertion(at: aliasLocalPt)
        #expect(aliasHit == aliasChar.location || aliasHit == aliasChar.location + 1)

        f.view.setSelectedRange(NSRange(location: aliasHit, length: 0))
        f.layoutHost()

        let aliasCaret = f.view.selectedRange().location
        #expect(aliasCaret == aliasChar.location || aliasCaret == aliasChar.location + 1)
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "[[超长目标笔记名称|短别名]]")) == "链接 [[超长目标笔记名称|短别名]] 结尾")
        // 离开第二行后，第二行自动折叠回实时预览。
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "**目标文字**")) == "前缀 目标文字 后缀")

        await f.close()
    }

    // MARK: - A2-②：非活动行复选框直接点击切换 [ ] ↔ [x]

    @Test func clickingCheckboxOnInactiveTaskLineTogglesWithoutExpandingSource() async throws {
        let source = "# 顶部标题\n- [ ] 非活动任务一\n  * [x] 缩进已完成任务\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        // 光标留在第一行，第二、三行处于非活动实时预览态。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "非活动任务一")) == "☐ 非活动任务一")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "缩进已完成任务")) == "  ☑ 缩进已完成任务")

        // 点击第二行非活动复选框 `☐`（位于行首 `-` 处）。
        let task1Line = ns.range(of: "- [ ] 非活动任务一")
        let box1Rect = f.view.firstRect(forCharacterRange: NSRange(location: task1Line.location, length: 1), actualRange: nil)
        try #require(!box1Rect.isEmpty)
        let point1 = f.window.convertPoint(fromScreen: CGPoint(x: box1Rect.midX, y: box1Rect.midY))
        try sendClick(to: f.view, in: f.window, at: point1, timestamp: 0, eventNumber: 1)
        f.layoutHost()

        #expect(f.view.string.contains("- [x] 非活动任务一"))
        #expect(f.view.selectedRange() == NSRange(location: 0, length: 0))
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "非活动任务一")) == "☑ 非活动任务一")

        // 再次点击切回 `[ ]`。
        let box1AgainRect = f.view.firstRect(forCharacterRange: NSRange(location: task1Line.location, length: 1), actualRange: nil)
        try #require(!box1AgainRect.isEmpty)
        let point1Again = f.window.convertPoint(fromScreen: CGPoint(x: box1AgainRect.midX, y: box1AgainRect.midY))
        try sendClick(to: f.view, in: f.window, at: point1Again, timestamp: 0.1, eventNumber: 2)
        f.layoutHost()
        #expect(f.view.string.contains("- [ ] 非活动任务一"))
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "非活动任务一")) == "☐ 非活动任务一")

        // 点击第三行带缩进的 `* [x]` 复选框。
        let task2Marker = (f.view.string as NSString).range(of: "* [x]")
        let box2Rect = f.view.firstRect(forCharacterRange: NSRange(location: task2Marker.location, length: 1), actualRange: nil)
        try #require(!box2Rect.isEmpty)
        let point2 = f.window.convertPoint(fromScreen: CGPoint(x: box2Rect.midX, y: box2Rect.midY))
        try sendClick(to: f.view, in: f.window, at: point2, timestamp: 0.2, eventNumber: 3)
        f.layoutHost()
        #expect(f.view.string.contains("  * [ ] 缩进已完成任务"))
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "缩进已完成任务")) == "  ☐ 缩进已完成任务")

        // 单步撤销恢复第三行勾选状态。
        f.view.undoManager?.undo()
        f.layoutHost()
        #expect(f.view.string.contains("  * [x] 缩进已完成任务"))
        #expect(try await f.text() == f.view.string)

        await f.close()
    }

    // MARK: - A2-③：跨行选择 + ⌘C 复制得到完整原始 Markdown 源码

    @Test func multiLineSelectionExpandsTouchedLinesAndCopiesRawMarkdownSource() async throws {
        let source = "# 标题\n**加粗**与[链接](https://example.org)\n- [ ] 待办与[[目标|别名]]\n> 引用行\n尾行\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        let start = ns.range(of: "# 标题").location
        let end = NSMaxRange(ns.range(of: "> 引用行"))
        let selection = NSRange(location: start, length: end - start)
        f.view.setSelectedRange(selection)
        f.layoutHost()

        // 选区覆盖的全部行均展开源码，未被选中的尾行不展开。
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "# 标题")) == "# 标题")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "**加粗**")) == "**加粗**与[链接](https://example.org)")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "[[目标|别名]]")) == "- [ ] 待办与[[目标|别名]]")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "> 引用行")) == "> 引用行")

        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        pasteboard.declareTypes(f.view.writablePasteboardTypes, owner: nil)
        #expect(f.view.writeSelection(to: pasteboard, types: f.view.writablePasteboardTypes))
        let copied = try #require(pasteboard.string(forType: .string))
        #expect(copied == ns.substring(with: selection))
        #expect(!copied.contains("\u{2060}"))
        #expect(!copied.contains("☐"))
        #expect(!copied.contains("•"))

        await f.close()
    }

    // MARK: - A2-④：切行与投影刷新零污染 UndoManager

    @Test func lineSwitchingAndLivePreviewRefreshNeverPolluteUndoManager() async throws {
        let source = "# 第一行\n**第二行**\n- [ ] 第三行\n> 第四行\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        // 纯切行不能产生撤销记录，也不标脏文档。
        #expect(f.view.undoManager?.canUndo != true)
        f.view.setSelectedRange(NSRange(location: ns.range(of: "**第二行**").location, length: 0))
        f.view.setSelectedRange(NSRange(location: ns.range(of: "- [ ] 第三行").location, length: 0))
        f.view.setSelectedRange(NSRange(location: ns.range(of: "> 第四行").location, length: 0))
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        #expect(f.view.undoManager?.canUndo != true)
        #expect(!f.document.dirty)

        // 输入 -> 移走多行 -> 移回 -> ⌘Z 准确撤销输入。
        let insertAt = NSMaxRange(ns.range(of: "# 第一行"))
        f.view.setSelectedRange(NSRange(location: insertAt, length: 0))
        f.view.breakUndoCoalescing()
        f.view.insertText("新增文字", replacementRange: NSRange(location: insertAt, length: 0))
        f.view.breakUndoCoalescing()
        try await ready(f)
        #expect(f.view.string.contains("# 第一行新增文字"))

        let afterInsert = f.view.string as NSString
        f.view.setSelectedRange(NSRange(location: afterInsert.range(of: "**第二行**").location, length: 0))
        f.view.setSelectedRange(NSRange(location: afterInsert.range(of: "> 第四行").location, length: 0))
        f.view.setSelectedRange(NSRange(location: 0, length: 0))

        #expect(f.view.undoManager?.canUndo == true)
        f.view.undoManager?.undo()
        try await ready(f)
        #expect(f.view.string == source)
        #expect(f.view.undoManager?.canUndo != true)
        #expect(try await f.text() == source)

        await f.close()
    }

    // MARK: - A2-⑤：⌘F 搜索命中隐藏 URL / 标记内部关键词时自动展开该行并精准选中

    @Test func findExpandsInactiveLineWhenMatchIsInsideHiddenURLOrWikiTarget() async throws {
        let source = "起始行\n见 [文档标题](https://hidden-host.example/secret-token) 与 [[hidden-wiki-note|显示别名]]。\n末尾行\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "文档标题")) == "见 文档标题 与 显示别名。")

        // 通过系统 NSTextFinder 查找栏搜索隐藏 URL 中的关键词。
        func findAction(_ action: NSTextFinder.Action) {
            let item = NSMenuItem()
            item.tag = action.rawValue
            f.view.performFindPanelAction(item)
        }
        func textFields(in view: NSView) -> [NSTextField] {
            (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap { textFields(in: $0) }
        }
        findAction(.showFindInterface)
        #expect(f.view.enclosingScrollView?.isFindBarVisible == true)
        let findBar = try #require(f.view.enclosingScrollView?.findBarView)
        let searchField = try #require(textFields(in: findBar).first { $0.isEditable })

        searchField.stringValue = "secret-token"
        if let action = searchField.action {
            NSApp.sendAction(action, to: searchField.target, from: searchField)
        }
        findAction(.nextMatch)
        f.layoutHost()

        let expectedURL = ns.range(of: "secret-token")
        #expect(f.view.selectedRange() == expectedURL)
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "文档标题"))
            == "见 [文档标题](https://hidden-host.example/secret-token) 与 [[hidden-wiki-note|显示别名]]。")

        // 切回起始行折叠后，再搜索隐藏双链目标名中的关键词。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "文档标题")) == "见 文档标题 与 显示别名。")

        searchField.stringValue = "hidden-wiki-note"
        if let action = searchField.action {
            NSApp.sendAction(action, to: searchField.target, from: searchField)
        }
        findAction(.nextMatch)
        f.layoutHost()

        let expectedTarget = ns.range(of: "hidden-wiki-note")
        #expect(f.view.selectedRange() == expectedTarget)
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "文档标题"))
            == "见 [文档标题](https://hidden-host.example/secret-token) 与 [[hidden-wiki-note|显示别名]]。")

        await f.close()
    }

    // MARK: - A2-⑥：中文 IME 组合输入期间不破坏 markedRange() 与提交

    @Test func chineseIMECompositionFreezesLivePreviewInvalidationAndPreservesMarkedRange() async throws {
        let source = "# 标题\n正文 **加粗** 词\n- 列表项\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        let bodyLine = ns.range(of: "正文 **加粗** 词")
        f.view.setSelectedRange(NSRange(location: bodyLine.location + 2, length: 0))
        f.layoutHost()
        let invalidationsBefore = f.view.livePreviewInvalidationCount

        f.view.setMarkedText("zhongwen", selectedRange: NSRange(location: 8, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(f.view.hasMarkedText())
        let marked = f.view.markedRange()
        #expect(marked.length == 8)
        let storedMarked = try #require(f.view.textStorage?.attributedSubstring(from: marked))
        // 组合期间不触发实时预览属性失效，且组合所在行保持展开与原生标记属性。
        #expect(f.view.livePreviewInvalidationCount == invalidationsBefore)
        let activeParagraph = try paragraphAttributedString(in: f.view, forLineContaining: "zhongwen")
        #expect(visibleText(activeParagraph).contains("**加粗**"))
        let localMarked = (activeParagraph.string as NSString).range(of: "zhongwen")
        #expect(localMarked.location != NSNotFound)
        #expect(activeParagraph.attributedSubstring(from: localMarked).isEqual(to: storedMarked))

        // 提交中文后自然同步内容与样式，切行后正常恢复实时预览。
        f.view.insertText("中文", replacementRange: NSRange(location: NSNotFound, length: 0))
        try await ready(f)
        #expect(!f.view.hasMarkedText())
        #expect(f.view.string.contains("正文中文 **加粗** 词"))
        #expect(try await f.text() == f.view.string)

        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "**加粗**")) == "正文中文 加粗 词")

        await f.close()
    }

    @Test func leftRightCrossLineAndCommandClickOnInactiveWikiAliasWork() async throws {
        let source = "# 标题\n见 [[长目标笔记|友好别名]] 文本\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        // 光标从第一行末尾右移跨入第二行，第一行折叠、第二行展开；再左移回到第一行。
        let line0End = ns.range(of: "# 标题").length
        f.view.setSelectedRange(NSRange(location: line0End, length: 0))
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "# 标题")) == "# 标题")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "友好别名")) == "见 友好别名 文本")

        f.view.moveRight(nil)
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "# 标题")) == "标题")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "友好别名")) == "见 [[长目标笔记|友好别名]] 文本")

        f.view.moveLeft(nil)
        f.layoutHost()
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "# 标题")) == "# 标题")
        #expect(visibleText(try paragraphAttributedString(in: f.view, forLineContaining: "友好别名")) == "见 友好别名 文本")

        // 非活动行上 ⌘+点击 双链别名可直接触发跳转回调。
        var clickedPosition: Int?
        f.view.onCommandLink = { clickedPosition = $0 }
        let aliasChar = ns.range(of: "友")
        let aliasRect = f.view.firstRect(forCharacterRange: aliasChar, actualRange: nil)
        try #require(!aliasRect.isEmpty)
        let winPt = f.window.convertPoint(fromScreen: CGPoint(x: aliasRect.midX, y: aliasRect.midY))
        try sendClick(to: f.view, in: f.window, at: winPt, modifiers: [.command], timestamp: 0, eventNumber: 20)
        let hit = try #require(clickedPosition)
        let wikiRange = ns.range(of: "长目标笔记|友好别名")
        #expect(NSLocationInRange(hit, wikiRange))

        await f.close()
    }

    // MARK: - A2-⑦：切行仅做受影响行局部属性失效，不触发全篇重排

    @Test func lineSwitchOnlyInvalidatesSymmetricDifferenceRangesInLongDocument() async throws {
        var lines: [String] = []
        lines.reserveCapacity(8000)
        for index in 0..<8000 {
            lines.append("第 \(index) 行：**加粗\(index)** 与 [链接\(index)](https://example.org/doc/\(index)) 和 [[目标笔记\(index)|别名\(index)]] 保持流畅编辑体验。")
        }
        let source = lines.joined(separator: "\n") + "\n"
        #expect(source.utf8.count >= 1_000_000)
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        let line10 = ns.lineRange(for: ns.range(of: "第 10 行"))
        let line11 = ns.lineRange(for: ns.range(of: "第 11 行"))
        let line6000 = ns.lineRange(for: ns.range(of: "第 6000 行"))

        f.view.setSelectedRange(NSRange(location: line10.location, length: 0))
        let countAfterLine10 = f.view.livePreviewInvalidationCount
        let styleAppsBefore = f.coordinator.styling.applications

        // 同一行内移动光标：零属性失效。
        f.view.setSelectedRange(NSRange(location: line10.location + 8, length: 0))
        #expect(f.view.livePreviewInvalidationCount == countAfterLine10)

        // 跨 5990 行跳转：仅失效 line10 与 line6000 两行，绝不失效全篇。
        let charsBeforeJump = f.view.livePreviewInvalidatedCharacters
        f.view.setSelectedRange(NSRange(location: line6000.location, length: 0))
        #expect(f.view.livePreviewInvalidationCount == countAfterLine10 + 1)
        #expect(f.view.lastLivePreviewInvalidatedRanges == [line10, line6000])
        let deltaChars = f.view.livePreviewInvalidatedCharacters - charsBeforeJump
        #expect(deltaChars == line10.length + line6000.length)
        #expect(deltaChars < ns.length / 500)

        // 跳到 line11 后连续上下移动 100 次，验证零重算及单步耗时，给 CI 调度抖动留出余量。
        f.view.setSelectedRange(NSRange(location: line11.location, length: 0))
        f.view.maximumMainWorkMilliseconds = 0
        for step in 0..<50 {
            let target = ns.lineRange(for: ns.range(of: "第 \(12 + step) 行"))
            f.view.setSelectedRange(NSRange(location: target.location, length: 0))
        }
        for step in (0..<50).reversed() {
            let target = ns.lineRange(for: ns.range(of: "第 \(12 + step) 行"))
            f.view.setSelectedRange(NSRange(location: target.location, length: 0))
        }
        #expect(f.coordinator.styling.applications == styleAppsBefore)
        let budgetMs = ProcessInfo.processInfo.environment["CI"] != nil ? 32.0 : 16.0
        #expect(f.view.maximumMainWorkMilliseconds < budgetMs)
        #expect(!f.document.dirty)
        #expect(f.view.undoManager?.canUndo != true)
        print("1 MiB 局部切行失效：utf8=\(source.utf8.count) utf16=\(ns.length) jump_chars=\(deltaChars) max_main_ms=\(String(format: "%.3f", f.view.maximumMainWorkMilliseconds))")

        await f.close()
    }
}
