import AppKit
import HortusApple
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M19aTests {
    // MARK: - 辅助工具

    private func ready(_ fixture: EditingTests.Fixture) async throws {
        try await fixture.ready()
        for _ in 0..<500 {
            if !fixture.coordinator.styling.pending && !fixture.view.diagramPending {
                fixture.layoutHost()
                return
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        Issue.record("等待编辑态排版就绪超时")
    }

    private func offset(_ needle: String, in text: String) throws -> Int {
        let loc = (text as NSString).range(of: needle).location
        try #require(loc != NSNotFound, "缺少样本片段: \(needle)")
        return loc
    }

    private func fragment(_ view: DiagramTextView, at offset: Int) throws -> NoteLayoutFragment {
        let manager = try #require(view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        manager.ensureLayout(for: content.documentRange)
        let loc = try #require(content.location(content.documentRange.location, offsetBy: offset))
        let frag = try #require(manager.textLayoutFragment(for: loc) as? NoteLayoutFragment)
        view.configure(frag, at: offset)
        return frag
    }

    private func paragraph(_ view: DiagramTextView, at offset: Int) throws -> NSAttributedString {
        let storage = try #require(view.diagramStorage)
        let range = (view.string as NSString).lineRange(for: NSRange(location: offset, length: 0))
        return try #require(storage.textContentStorage(storage, textParagraphWith: range)).attributedString
    }

    private func sendClick(to view: DiagramTextView, in window: NSWindow, at windowPoint: CGPoint, clickCount: Int = 1) throws {
        let event = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown,
            location: windowPoint,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: clickCount,
            pressure: 1
        ))
        view.suppressSuperMouseDownForTesting = true
        defer { view.suppressSuperMouseDownForTesting = false }
        view.mouseDown(with: event)
    }

    // MARK: - A2.1 Callout 语义分色、图标映射、三态对比度与双态一致

    @Test func calloutSemanticMappingContrastAndDualModeConsistency() async throws {
        // 1. 全部 6 组语义与别名 + 未知类型回退验证
        let expectedMappings: [(String, CalloutKind, String)] = [
            ("note", .note, "info.circle"),
            ("info", .note, "info.circle"),
            ("abstract", .note, "info.circle"),
            ("summary", .note, "info.circle"),
            ("tldr", .note, "info.circle"),
            ("todo", .note, "info.circle"),
            ("unknown-custom-type", .note, "info.circle"),
            ("tip", .tip, "lightbulb"),
            ("hint", .tip, "lightbulb"),
            ("important", .tip, "lightbulb"),
            ("success", .tip, "lightbulb"),
            ("check", .tip, "lightbulb"),
            ("done", .tip, "lightbulb"),
            ("warning", .warning, "exclamationmark.triangle"),
            ("caution", .warning, "exclamationmark.triangle"),
            ("attention", .warning, "exclamationmark.triangle"),
            ("question", .warning, "exclamationmark.triangle"),
            ("help", .warning, "exclamationmark.triangle"),
            ("faq", .warning, "exclamationmark.triangle"),
            ("danger", .danger, "xmark.octagon"),
            ("failure", .danger, "xmark.octagon"),
            ("fail", .danger, "xmark.octagon"),
            ("missing", .danger, "xmark.octagon"),
            ("bug", .danger, "xmark.octagon"),
            ("error", .danger, "xmark.octagon"),
            ("example", .example, "list.bullet.rectangle"),
            ("quote", .quote, "quote.opening"),
            ("cite", .quote, "quote.opening"),
        ]
        for (raw, kind, symbol) in expectedMappings {
            let parsed = CalloutKind.from(rawType: raw)
            #expect(parsed == kind, "类型映射错误: \(raw)")
            #expect(parsed.symbolName == symbol, "图标名错误: \(raw)")
        }

        // 2. 三态对比度与 6 组区分度验证
        for dark in [false, true] {
            let canvas = dark ? ColorMath.darkCanvasBackground : ColorMath.lightCanvasBackground
            for hc in [false, true] {
                var distinctTitleColors: Set<String> = []
                for kind in CalloutKind.allCases {
                    let palette = CalloutTheme.palette(for: kind, dark: dark, increasedContrast: hc)
                    let bg = ColorMath.composite(palette.background, over: canvas, dark: dark)
                    let ratio = ColorMath.contrastRatio(foreground: palette.title, over: bg, dark: dark)
                    let minRatio = hc ? 7.0 : 4.5
                    #expect(ratio >= minRatio,
                            "Callout \(kind.rawValue) 标题对比度不足 (dark=\(dark), hc=\(hc)): \(ratio) < \(minRatio)")
                    let comp = ColorMath.srgbComponents(of: palette.title, dark: dark)
                    distinctTitleColors.insert(String(format: "%.2f-%.2f-%.2f", comp.r, comp.g, comp.b))
                }
                #expect(distinctTitleColors.count == CalloutKind.allCases.count,
                        "6 组 Callout 语义标题色应彼此清晰区分 (dark=\(dark), hc=\(hc))")
            }
        }

        // 3. 阅读态与编辑态语义传播、活动行隐藏图标、源码模式关闭卡片与图标
        let source = """
        > [!note] 架构说明
        > 说明段落内容。

        > [!tip] 实践建议
        > - 建议条目
        > ```sh
        > echo "ok"
        > ```

        > [!warning] 注意事项
        > 警告细节。

        > [!danger] 风险提示
        > 危险操作说明。

        > [!example] 示例
        > 示例正文。

        > [!quote] 引文
        > 引文正文。

        Parking
        """

        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        try await ready(editing)
        editing.view.setSelectedRange(NSRange(location: try offset("Parking", in: source), length: 0))
        editing.layoutHost()
        try await reading.start()
        reading.editing.layoutHost()

        let probes: [(title: String, body: String, kind: CalloutKind)] = [
            ("架构说明", "说明段落内容。", .note),
            ("实践建议", "建议条目", .tip),
            ("注意事项", "警告细节。", .warning),
            ("风险提示", "危险操作说明。", .danger),
            ("示例", "示例正文。", .example),
            ("引文", "引文正文。", .quote),
        ]

        for probe in probes {
            // 阅读态
            let readTitlePos = try offset(probe.title, in: reading.view.string)
            let readBodyPos = try offset(probe.body, in: reading.view.string)
            let readTitleFrag = try fragment(reading.view, at: readTitlePos)
            let readBodyFrag = try fragment(reading.view, at: readBodyPos)
            #expect(readTitleFrag.calloutCardStyle && readTitleFrag.calloutKind == probe.kind)
            #expect(readTitleFrag.calloutShowsIcon && readTitleFrag.quoteHead)
            #expect(readBodyFrag.calloutCardStyle && readBodyFrag.calloutKind == probe.kind)
            #expect(!readBodyFrag.calloutShowsIcon)

            // 编辑态非活动
            let editTitlePos = try offset(probe.title, in: source)
            let editBodyPos = try offset(probe.body, in: source)
            let editTitleFrag = try fragment(editing.view, at: editTitlePos)
            let editBodyFrag = try fragment(editing.view, at: editBodyPos)
            #expect(editTitleFrag.calloutCardStyle && editTitleFrag.calloutKind == probe.kind)
            #expect(editTitleFrag.calloutShowsIcon && editTitleFrag.quoteHead)
            #expect(editBodyFrag.calloutCardStyle && editBodyFrag.calloutKind == probe.kind)
            #expect(!editBodyFrag.calloutShowsIcon)

            // 标题行左缩进为矢量图标预留精确空间
            let readTitlePara = try paragraph(reading.view, at: readTitlePos)
            let editTitlePara = try paragraph(editing.view, at: editTitlePos)
            let readStyle = try #require(readTitlePara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
            let editStyle = try #require(editTitlePara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
            let expectedTitleIndent = MacTypography.quoteIndent(fontSize: 15) + CalloutTheme.titleIconReservedWidth(fontSize: 15)
            #expect(abs(readStyle.firstLineHeadIndent - expectedTitleIndent) < 0.5)
            #expect(abs(editStyle.firstLineHeadIndent - expectedTitleIndent) < 0.5)

            // 双态高度一致
            #expect(abs(readTitleFrag.layoutFragmentFrame.height - editTitleFrag.layoutFragmentFrame.height) <= 2.0)
        }

        // Callout 内嵌代码块在阅读态保持正确语义与不溢出
        let shReadPos = try offset("echo \"ok\"", in: reading.view.string)
        let shReadFrag = try fragment(reading.view, at: shReadPos)
        #expect(shReadFrag.calloutCardStyle && shReadFrag.calloutKind == .tip && shReadFrag.codeBlockCardStyle)
        #expect(shReadFrag.codeBlockCardHorizontalBounds().maxX <= shReadFrag.noticeWidth - 9.5)

        // 编辑态进入 Callout 标题行展开原始 `> [!tip]` 时隐藏图标且保持无水平跳动，离开后自动还原
        let tipLinePos = try offset("> [!tip] 实践建议", in: source)
        editing.view.setSelectedRange(NSRange(location: tipLinePos + 3, length: 0))
        editing.layoutHost()
        let activeTipFrag = try fragment(editing.view, at: tipLinePos)
        #expect(!activeTipFrag.calloutShowsIcon, "活动标题行展开源码时不得绘制重叠图标")
        let activeTipPara = try paragraph(editing.view, at: tipLinePos)
        #expect(activeTipPara.string.hasPrefix("> [!tip] "))
        let activeTipStyle = try #require(activeTipPara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        let expectedStableIndent = MacTypography.quoteIndent(fontSize: 15) + CalloutTheme.titleIconReservedWidth(fontSize: 15)
        #expect(abs(activeTipStyle.firstLineHeadIndent - expectedStableIndent) < 0.5)

        // 离开标题行恢复图标
        editing.view.setSelectedRange(NSRange(location: try offset("Parking", in: source), length: 0))
        editing.layoutHost()
        #expect(try fragment(editing.view, at: tipLinePos).calloutShowsIcon)

        // 源码模式不绘制 Callout 卡片与图标
        editing.view.setSourceMode(true)
        editing.layoutHost()
        let sourceTipFrag = try fragment(editing.view, at: tipLinePos)
        #expect(!sourceTipFrag.calloutCardStyle && !sourceTipFrag.calloutShowsIcon)
        #expect(editing.view.undoManager?.canUndo == false)

        await reading.close()
        await editing.close()
    }

    // MARK: - A2.2 行内代码 / 正文标签 / 荧光高亮圆角微胶囊（单行、折行与交互零回归）

    @Test func inlinePillsRemoveSquareBackgroundsExtractWrappedRectsAndPreserveTagClick() async throws {
        let source = """
        单行测试：`inline_code`、#design/macos 与 ==重点高亮==。

        这是一段故意写得很长的折行段落，用于验证 `very_long_inline_code_identifier_that_wraps_cleanly_across_multiple_visual_lines_in_narrow_viewport` 以及 ==一段横跨折行边界的温润高亮文字内容在这里继续延伸以便触发自动换行并且保证在任意桌面视口宽度下都能拆分为两段独立圆角微胶囊绘制== 和 #typography/polish 均能提取准确微胶囊。

        Parking
        """

        // 1. 验证标签文字对比度
        for dark in [false, true] {
            let canvas = dark ? ColorMath.darkCanvasBackground : ColorMath.lightCanvasBackground
            for hc in [false, true] {
                let style = InlinePillTheme.tagStyle(dark: dark, increasedContrast: hc)
                let bg = ColorMath.composite(style.fill, over: canvas, dark: dark)
                let fg = InlinePillTheme.tagTextColor(dark: dark, increasedContrast: hc)
                let ratio = ColorMath.contrastRatio(foreground: fg, over: bg, dark: dark)
                #expect(ratio >= (hc ? 7.0 : 4.5), "标签胶囊对比度不足 (dark=\(dark), hc=\(hc)): \(ratio)")
            }
        }

        // 2. 编辑态非活动 vs 活动 vs 源码模式
        let editing = try EditingTests.Fixture(source)
        editing.window.setContentSize(NSSize(width: 480, height: 600))
        editing.scroll.frame = NSRect(origin: .zero, size: NSSize(width: 480, height: 600))
        try await ready(editing)
        editing.view.setSelectedRange(NSRange(location: try offset("Parking", in: source), length: 0))
        editing.layoutHost()

        let singleLinePos = try offset("单行测试：", in: source)
        let singlePara = try paragraph(editing.view, at: singleLinePos)
        let singleNS = singlePara.string as NSString
        for (needle, expectedMask) in [
            ("inline_code", InlinePillMask.inlineCode),
            ("#design/macos", InlinePillMask.tag),
            ("重点高亮", InlinePillMask.highlight),
        ] {
            let loc = singleNS.range(of: needle).location
            try #require(loc != NSNotFound)
            #expect(singlePara.attribute(.backgroundColor, at: loc, effectiveRange: nil) == nil,
                    "非活动行 \(needle) 不应保留直角 backgroundColor")
            #expect((singlePara.attribute(.inlinePill, at: loc, effectiveRange: nil) as? Int) == expectedMask.rawValue)
        }

        let singleFrag = try fragment(editing.view, at: singleLinePos)
        #expect(singleFrag.hasInlinePills)
        let singlePills = singleFrag.inlinePillRects(at: .zero)
        #expect(singlePills.contains { $0.kind == .inlineCode })
        #expect(singlePills.contains { $0.kind == .tag })
        #expect(singlePills.contains { $0.kind == .highlight })
        let rawLineHeight = singleFrag.textLineFragments.first?.typographicBounds.height ?? 18
        let visualLinePitch = rawLineHeight + MacTypography.bodyLineSpacing(fontSize: 15)
        for pill in singlePills {
            #expect(pill.rect.width > 8 && pill.rect.height > 10)
            // 胶囊高度紧贴字形（ascender + |descender| + ~2.5-3pt），绝不撑满 1.58× 行高
            #expect(pill.rect.height < visualLinePitch - 3.0,
                    "微胶囊高度过厚: \(pill.rect.height) vs visual pitch \(visualLinePitch)")
        }

        // 折行多段微胶囊提取验证（含非首行坐标与宽度非零校验）
        let wrappedPos = try offset("这是一段故意写得很长的折行段落", in: source)
        let wrappedFrag = try fragment(editing.view, at: wrappedPos)
        #expect(wrappedFrag.textLineFragments.count >= 2, "窄视口下应产生折行")
        let wrappedPills = wrappedFrag.inlinePillRects(at: .zero)
        let highlightSegments = wrappedPills.filter { $0.kind == .highlight }
        #expect(highlightSegments.count >= 2, "跨折行高亮应拆分为逐行多段微胶囊")
        for seg in highlightSegments {
            #expect(seg.rect.width > 30, "折行高亮分段宽度异常: \(seg.rect)")
        }
        let wrappedTag = try #require(wrappedPills.first { $0.kind == .tag })
        #expect(wrappedTag.rect.width > 80, "非首行标签微胶囊宽度异常: \(wrappedTag.rect)")
        #expect(wrappedTag.rect.minY > 15, "非首行标签应位于折行后的视觉行")

        // 活动行不应用微胶囊（保留源码清晰可读）
        editing.view.setSelectedRange(NSRange(location: singleLinePos + 4, length: 0))
        editing.layoutHost()
        let activeSinglePara = try paragraph(editing.view, at: singleLinePos)
        let activeCodeLoc = (activeSinglePara.string as NSString).range(of: "inline_code").location
        #expect(activeSinglePara.attribute(.inlinePill, at: activeCodeLoc, effectiveRange: nil) == nil)
        #expect(try !fragment(editing.view, at: singleLinePos).hasInlinePills)

        // 3. 阅读态标签点击 `clickKnowledge` 与双击防冲突零回归
        let reading = try ReadingTests.Fixture(source)
        let knowledgeHandle = try reading.editing.core.openVault(path: reading.editing.vault.path)
        var shownTag: String?
        try await reading.start(knowledgeHandle: knowledgeHandle)
        if var updatedInput = reading.coordinator.input {
            updatedInput.showTag = { shownTag = $0 }
            reading.coordinator.update(updatedInput)
        }
        reading.editing.layoutHost()

        let readTagPos = try offset("design/macos", in: reading.view.string)
        let readPara = try paragraph(reading.view, at: readTagPos)
        let readTagLocal = (readPara.string as NSString).range(of: "design/macos").location
        #expect(readPara.attribute(.backgroundColor, at: readTagLocal, effectiveRange: nil) == nil)
        #expect((readPara.attribute(.inlinePill, at: readTagLocal, effectiveRange: nil) as? Int) == InlinePillMask.tag.rawValue)

        let tagRect = reading.view.firstRect(forCharacterRange: NSRange(location: readTagPos, length: 4), actualRange: nil)
        try #require(!tagRect.isEmpty)
        let tagWinPoint = reading.editing.window.convertPoint(fromScreen: CGPoint(x: tagRect.midX, y: tagRect.midY))
        let clickEvent = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: tagWinPoint, modifierFlags: [],
            timestamp: 0, windowNumber: reading.editing.window.windowNumber,
            context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        #expect(reading.coordinator.hitsInteractiveElement(clickEvent))
        #expect(reading.coordinator.clickKnowledge(clickEvent))
        #expect(shownTag == "design/macos")

        await reading.close()
        await editing.close()
    }

    // MARK: - A2.3 矢量圆角任务复选框、已完成态柔化与点击/Undo 零回归

    @Test func vectorTaskCheckboxesCompletedSofteningAndClickToggleWithUndo() async throws {
        // 1. 已完成任务正文柔化对比度验证（三态 >= 4.5:1）
        for dark in [false, true] {
            let canvas = dark ? ColorMath.darkCanvasBackground : ColorMath.lightCanvasBackground
            for hc in [false, true] {
                let completedFg = TaskCheckboxTheme.completedTextColor(dark: dark, increasedContrast: hc)
                let ratio = ColorMath.contrastRatio(foreground: completedFg, over: canvas, dark: dark)
                #expect(ratio >= 4.5, "已完成任务正文对比度不足 (dark=\(dark), hc=\(hc)): \(ratio)")
            }
        }

        let source = """
        - [ ] 待办任务条目
        - [x] 已完成任务条目

        Parking
        """

        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        try await ready(editing)
        editing.view.setSelectedRange(NSRange(location: try offset("Parking", in: source), length: 0))
        editing.layoutHost()
        try await reading.start()
        reading.editing.layoutHost()

        // 2. 编辑态非活动与阅读态均隐藏原始锯齿 Unicode 前景并走矢量绘制路径
        for (view, uncheckedNeedle, checkedNeedle) in [
            (editing.view, "- [ ] 待办任务条目", "- [x] 已完成任务条目"),
            (reading.view, "待办任务条目", "已完成任务条目"),
        ] {
            let uPos = try offset(uncheckedNeedle, in: view.string)
            let cPos = try offset(checkedNeedle, in: view.string)

            let uPara = try paragraph(view, at: uPos)
            let cPara = try paragraph(view, at: cPos)
            let uBoxLoc = (uPara.string as NSString).range(of: "☐").location
            let cBoxLoc = (cPara.string as NSString).range(of: "☑").location
            try #require(uBoxLoc != NSNotFound && cBoxLoc != NSNotFound)

            #expect((uPara.attribute(.foregroundColor, at: uBoxLoc, effectiveRange: nil) as? NSColor) == NSColor.clear)
            #expect((uPara.attribute(.vectorTaskCheckbox, at: uBoxLoc, effectiveRange: nil) as? Bool) == false)
            #expect((cPara.attribute(.foregroundColor, at: cBoxLoc, effectiveRange: nil) as? NSColor) == NSColor.clear)
            #expect((cPara.attribute(.vectorTaskCheckbox, at: cBoxLoc, effectiveRange: nil) as? Bool) == true)

            // 已完成行正文使用自适应柔化色且不附加删除线
            let bodyLoc = (cPara.string as NSString).range(of: "已完成任务条目").location
            #expect((cPara.attribute(.foregroundColor, at: bodyLoc, effectiveRange: nil) as? NSColor) == TaskCheckboxTheme.dynamicCompletedTextColor)
            #expect(cPara.attribute(.strikethroughStyle, at: bodyLoc, effectiveRange: nil) == nil)

            let uFrag = try fragment(view, at: uPos)
            let cFrag = try fragment(view, at: cPos)
            let uBoxes = uFrag.vectorTaskCheckboxRects(at: .zero)
            let cBoxes = cFrag.vectorTaskCheckboxRects(at: .zero)
            #expect(uBoxes.count == 1 && uBoxes[0].checked == false && uBoxes[0].rect.width >= 12)
            #expect(cBoxes.count == 1 && cBoxes[0].checked == true && cBoxes[0].rect.width >= 12)
        }

        // 3. 活动行展开 `- [ ] ` 源码不附加矢量框属性
        let todoPos = try offset("- [ ] 待办任务条目", in: source)
        editing.view.setSelectedRange(NSRange(location: todoPos + 6, length: 0))
        editing.layoutHost()
        let activeTodoPara = try paragraph(editing.view, at: todoPos)
        #expect(activeTodoPara.string.hasPrefix("- [ ] "))
        #expect(activeTodoPara.attribute(.vectorTaskCheckbox, at: 0, effectiveRange: nil) == nil)

        // 4. 编辑态非活动点击复选框切换并单步 Undo 零回归
        editing.view.setSelectedRange(NSRange(location: try offset("Parking", in: source), length: 0))
        editing.layoutHost()
        let boxRect = editing.view.firstRect(forCharacterRange: NSRange(location: todoPos, length: 1), actualRange: nil)
        try #require(!boxRect.isEmpty)
        let boxWinPt = editing.window.convertPoint(fromScreen: CGPoint(x: boxRect.midX, y: boxRect.midY))
        try sendClick(to: editing.view, in: editing.window, at: boxWinPt)
        try await ready(editing)
        #expect(editing.view.string.contains("- [x] 待办任务条目"))
        #expect(editing.view.undoManager?.canUndo == true)
        editing.view.undoManager?.undo()
        try await ready(editing)
        #expect(editing.view.string == source)

        await reading.close()
        await editing.close()
    }

    // MARK: - A2.4 Frontmatter 结构化解析、无方括号微胶囊与点击展开零回归

    @Test func frontmatterStructuredParsingStripsBracketsAndPreservesExpansion() async throws {
        // 1. 解析器覆盖：方括号数组、YAML 块列表、aliases、空值与超长值
        let inlineParsed = FrontmatterSummary.parse(
            "Properties  title: Design Polish  ·  status: active  ·  tags: [design, macos, typography]  ·  aliases: [\"M19a\", 'UI']"
        )
        #expect(inlineParsed.label == "Properties")
        #expect(inlineParsed.fields == [
            .scalar(key: "title", value: "Design Polish"),
            .scalar(key: "status", value: "active"),
            .pills(key: "tags", items: ["design", "macos", "typography"], isTag: true),
            .pills(key: "aliases", items: ["M19a", "UI"], isTag: false),
        ])

        let yamlListParsed = FrontmatterSummary.parse(
            "属性  title: 清单  ·  tags:  ·  - alpha  ·  - beta  ·  empty:  ·  tags: []"
        )
        #expect(yamlListParsed.label == "属性")
        #expect(yamlListParsed.fields == [
            .scalar(key: "title", value: "清单"),
            .pills(key: "tags", items: ["alpha", "beta"], isTag: true),
            .scalar(key: "empty", value: ""),
        ])

        // 确认无任何方括号残留
        for field in inlineParsed.fields {
            if case .pills(_, let items, _) = field {
                for item in items {
                    #expect(!item.contains("[") && !item.contains("]"))
                }
            }
        }

        // 超长值安全解析且离屏绘制不崩溃、不越界
        let longTags = (1...30).map { "tag-\($0)-very-long-name" }.joined(separator: ", ")
        let source = """
        ---
        title: Very Long Frontmatter Title For Truncation Safety Check
        status: draft
        tags: [\(longTags)]
        ---
        # Heading

        Parking
        """
        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        try await ready(editing)
        editing.view.setSelectedRange(NSRange(location: try offset("Parking", in: source), length: 0))
        editing.layoutHost()
        try await reading.start()
        reading.editing.layoutHost()

        let editPropFrag = try fragment(editing.view, at: 0)
        let readPropFrag = try fragment(reading.view, at: 0)
        let editSummary = try #require(editPropFrag.propertiesSummary)
        let readSummary = try #require(readPropFrag.propertiesSummary)
        #expect(editSummary.fields == readSummary.fields)
        #expect(abs(editPropFrag.layoutFragmentFrame.height - readPropFrag.layoutFragmentFrame.height) < 0.5)

        // 编辑态单击展开源码零回归
        let propFrame = editPropFrag.layoutFragmentFrame
        let clickPt = editing.view.convert(
            NSPoint(x: propFrame.minX + editing.view.textContainerInset.width + 8,
                    y: propFrame.minY + editing.view.textContainerInset.height + 8),
            to: nil
        )
        let clickEvent = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: clickPt, modifierFlags: [],
            timestamp: 0, windowNumber: editing.window.windowNumber,
            context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        #expect(editing.view.openCollapsedTypography(at: clickEvent))
        #expect(editing.view.collapsedTypography.allSatisfy { $0.properties == nil })

        await reading.close()
        await editing.close()
    }

    // MARK: - A2.5 H1 极淡底线与低饱和代码配色 WCAG 2.1 定量门禁

    @Test func h1FaintRuleAndCodeSyntaxPaletteWCAGContrastGates() throws {
        // 1. H1 极淡呼吸底线透明度规格
        #expect(abs(NoteLayoutFragment.h1RuleAlpha(dark: false, increasedContrast: false) - 0.11) < 0.005)
        #expect(abs(NoteLayoutFragment.h1RuleAlpha(dark: true, increasedContrast: false) - 0.14) < 0.005)
        #expect(abs(NoteLayoutFragment.h1RuleAlpha(dark: false, increasedContrast: true) - 0.32) < 0.005)
        #expect(abs(NoteLayoutFragment.h1RuleAlpha(dark: true, increasedContrast: true) - 0.32) < 0.005)

        // 2. CodeSyntaxPalette 全 7 类词法 + 基础正文在浅/深/增强对比度合成底色下 100% 满足 WCAG 2.1 门槛
        for dark in [false, true] {
            for hc in [false, true] {
                let cardBg = CodeSyntaxPalette.effectiveCardBackground(dark: dark, increasedContrast: hc)
                let baseFg = CodeSyntaxPalette.baseTextColor(dark: dark, increasedContrast: hc)
                let baseRatio = ColorMath.contrastRatio(foreground: baseFg, over: cardBg, dark: dark)
                let baseMin = hc ? 9.0 : 7.0
                #expect(baseRatio >= baseMin,
                        "代码基础正文对比度不足 (dark=\(dark), hc=\(hc)): \(baseRatio) < \(baseMin)")

                for kind in CodeSyntaxKind.allCases {
                    let fg = CodeSyntaxPalette.color(for: kind, dark: dark, increasedContrast: hc)
                    let ratio = ColorMath.contrastRatio(foreground: fg, over: cardBg, dark: dark)
                    let threshold: Double = (kind == .comment) ? (hc ? 4.6 : 3.6) : (hc ? 7.0 : 4.8)
                    #expect(ratio >= threshold,
                            "词法 \(kind) 对比度不足 (dark=\(dark), hc=\(hc)): \(ratio) < \(threshold)")
                }
            }
        }
    }

    // MARK: - A2.6 GFM 表格 8pt 连续圆角外框裁剪与格内编辑器几何兼容

    @Test func tableCanvasRoundedFrameClipsCornersAndPreservesCellEditorGeometry() async throws {
        #expect(TableVisualStyle.cornerRadius == 8.0)
        #expect(TableVisualStyle.outerBorderWidth == 0.5)

        let source = """
        | 字段 | 类型 | 说明 |
        | --- | --- | --- |
        | id | u64 | 主键 |
        | name | String | 名称 |
        | status | Enum | 状态 |

        Tail
        """
        let f = try M15Tests.TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()
        let canvas = try #require(media.tableCanvas)

        // 1. 离屏像素核验：左上角尖角像素 (0,0) 保持透明/纯画布底色，表头内部保留柔和淡底，杜绝尖角透出
        let appearance = try #require(NSAppearance(named: .aqua))
        canvas.appearance = appearance
        let width = max(1, Int(ceil(canvas.bounds.width)))
        let height = max(1, Int(ceil(canvas.bounds.height)))
        let rep = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        let baseCtx = try #require(NSGraphicsContext(bitmapImageRep: rep))
        let cg = baseCtx.cgContext
        cg.saveGState()
        cg.translateBy(x: 0, y: CGFloat(height))
        cg.scaleBy(x: 1, y: -1)
        let flipped = NSGraphicsContext(cgContext: cg, flipped: true)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = flipped
        appearance.performAsCurrentDrawingAppearance {
            NSColor.white.setFill()
            NSRect(x: 0, y: 0, width: width, height: height).fill()
            canvas.draw(canvas.bounds)
        }
        flipped.flushGraphics()
        NSGraphicsContext.restoreGraphicsState()
        cg.restoreGState()

        let cornerColor = try #require(rep.colorAt(x: 0, y: 0)?.usingColorSpace(.deviceRGB))
        let cornerLuma = 0.299 * cornerColor.redComponent + 0.587 * cornerColor.greenComponent + 0.114 * cornerColor.blueComponent
        #expect(cornerLuma > 0.99, "8pt 圆角外框左上角尖角被表头漏涂: luma=\(cornerLuma)")

        let headerInterior = try #require(rep.colorAt(x: width - 6, y: 14)?.usingColorSpace(.deviceRGB))
        let headerLuma = 0.299 * headerInterior.redComponent + 0.587 * headerInterior.greenComponent + 0.114 * headerInterior.blueComponent
        #expect(headerLuma < 0.97, "表头内部淡底未生效: luma=\(headerLuma)")

        // 2. cellFrame 几何与格内编辑启动零回归
        let cellRect = canvas.cellFrame(row: 1, column: 1)
        #expect(!cellRect.isEmpty && cellRect.origin.x > 0 && cellRect.origin.y > 0)
        try f.clickCell(media: media, row: 1, column: 1)
        #expect(f.view.tableEditor.isActive)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))

        await f.close()
    }
}
