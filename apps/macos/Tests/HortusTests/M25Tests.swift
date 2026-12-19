import AppKit
import Foundation
import HortusApple
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M25Tests {
    // MARK: - 通用等待与辅助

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

    private func waitForCondition(
        timeoutMilliseconds: Int = 2000,
        _ predicate: () -> Bool
    ) async throws -> Bool {
        let iterations = max(1, timeoutMilliseconds / 10)
        for _ in 0..<iterations {
            if predicate() { return true }
            try await Task.sleep(for: .milliseconds(10))
        }
        return predicate()
    }

    private func keyEvent(
        characters: String,
        modifiers: NSEvent.ModifierFlags,
        window: NSWindow
    ) throws -> NSEvent {
        try #require(NSEvent.keyEvent(
            with: .keyDown,
            location: .zero,
            modifierFlags: modifiers,
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            characters: characters,
            charactersIgnoringModifiers: characters,
            isARepeat: false,
            keyCode: 0
        ))
    }

    private func findFirst<T: NSView>(_ type: T.Type, in root: NSView) -> T? {
        if let hit = root as? T { return hit }
        for child in root.subviews {
            if let hit = findFirst(type, in: child) { return hit }
        }
        return nil
    }

    // MARK: - A1. 显隐策略、响应式窄宽溢出与视觉几何契约

    @Test func a1VisibilityPolicyMatrixCoversAllFileKindsModesAndFocus() {
        // Markdown 编辑态（实时预览与源码模式）显示工具栏
        #expect(FormatToolbarPolicy.isVisible(hasDocument: true, isReading: false, isMarkdown: true, inFocusMode: false))

        // 阅读态隐藏
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: true, isReading: true, isMarkdown: true, inFocusMode: false))

        // 无文档 / 加载中 / 错误态隐藏
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: false, isReading: false, isMarkdown: true, inFocusMode: false))

        // Mermaid 专注浮层打开时隐藏
        #expect(!FormatToolbarPolicy.isVisible(hasDocument: true, isReading: false, isMarkdown: true, inFocusMode: true))

        // .mmd 与全部 7 种伴随纯文本一律隐藏
        let nonMarkdownPaths = [
            "diagram.mmd",
            "notes.txt",
            "config.yaml",
            "config.yml",
            "Cargo.toml",
            "data.json",
            "metrics.csv",
            "records.tsv",
        ]
        for path in nonMarkdownPaths {
            let isMd = HortusFile.isMarkdown(path)
            #expect(!isMd, "\(path) 不应被识别为 Markdown")
            #expect(!FormatToolbarPolicy.isVisible(
                hasDocument: true,
                isReading: false,
                isMarkdown: isMd,
                inFocusMode: false
            ))
        }

        // 5 种 Markdown 后缀编辑态显示
        for path in [
            "note.md", "guide.markdown", "legacy.mkd", "UPPER.MKD", "plan.mdown", "draft.mkdn",
        ] {
            let isMd = HortusFile.isMarkdown(path)
            #expect(isMd)
            #expect(FormatToolbarPolicy.isVisible(
                hasDocument: true,
                isReading: false,
                isMarkdown: isMd,
                inFocusMode: false
            ))
        }
    }

    @Test func a1ResponsiveLayoutAndGeometryContractAcrossAllWidths() throws {
        let allExpected = Set(MarkdownFormatAction.allActions)
        #expect(allExpected.count == 25)
        #expect(MarkdownFormatAction.allActions.count == 25)

        // 1. 避让底栏拖拽手柄（ResizeHandle(region: .bottom) 向上侵入 4 pt）几何契约
        #expect(FormatToolbarMetrics.barHeight == 36.0)
        #expect(FormatToolbarMetrics.buttonHeight == 26.0)
        #expect(FormatToolbarMetrics.bottomClearance >= 5.0)
        #expect(FormatToolbarMetrics.bottomClearance > FormatToolbarMetrics.bottomResizeHandleIntrusion)
        #expect(FormatToolbarMetrics.buttonCornerRadius == ChromeMetrics.controlRadius)

        // 2. 逐档检验 1200 / 720 / 620 / 480 / 380 / 280 pt（另含极窄 180 / 100 / 40 pt）
        let wideWidths: [CGFloat] = [1200, 720, 620]
        for width in wideWidths {
            let partition = FormatToolbarLayout.compute(availableWidth: width)
            #expect(partition.visibleGroups.count == 5, "宽屏 \(width) pt 应展示全部 5 组")
            #expect(partition.overflowItems.isEmpty, "宽屏 \(width) pt 不应出现溢出项")
            #expect(!partition.showsOverflowButton)
            #expect(partition.totalWidth <= width)
            #expect(partition.allCoveredActions.count == 25)
            #expect(Set(partition.allCoveredActions) == allExpected)
        }

        let narrowWidths: [CGFloat] = [480, 380, 280, 180, 100, 40]
        var previousVisibleCount = FormatToolbarLayout.canonicalItems.count
        for width in narrowWidths {
            let partition = FormatToolbarLayout.compute(availableWidth: width)
            #expect(partition.showsOverflowButton, "窄宽 \(width) pt 应呈现溢出菜单按钮")
            #expect(!partition.overflowItems.isEmpty)
            #expect(partition.totalWidth <= width, "宽度 \(width) pt 下总宽 \(partition.totalWidth) 越界")
            #expect(partition.visibleItems.count <= previousVisibleCount)
            previousVisibleCount = partition.visibleItems.count

            // 可见项 + 溢出项并集完整覆盖全部 25 项动作，零重复零遗漏
            let covered = partition.allCoveredActions
            #expect(covered.count == 25, "宽度 \(width) pt 动作总数异常: \(covered.count)")
            #expect(Set(covered) == allExpected, "宽度 \(width) pt 存在缺失或重复动作")
            #expect(Set(partition.visibleActions).isDisjoint(with: Set(partition.overflowActions)))
        }

        // 3. 380 pt（620 pt 轻量窗展开 240 pt 大纲）精确收折尾部列表与块级组
        let p380 = FormatToolbarLayout.compute(availableWidth: 380)
        #expect(p380.visibleGroups.count == 3)
        #expect(p380.overflowActions.contains(.unorderedList))
        #expect(p380.overflowActions.contains(.table))
        #expect(p380.overflowActions.contains(.diagram))

        // 4. 校验真实 AppKit 控件条在宽屏（800 pt）与窄屏（380 pt）上的实际帧、底部留白、图标与菜单
        let strip = FormatToolbarStripView(frame: NSRect(x: 0, y: 0, width: 800, height: FormatToolbarMetrics.barHeight))
        strip.apply(
            context: .empty,
            isComposing: false,
            isEditingTableCell: false,
            isReadOnlyOrLocked: false,
            dark: false,
            increasedContrast: false,
            availableWidth: 800
        )
        strip.layoutSubtreeIfNeeded()
        #expect(strip.overflowButtonView.isHidden)
        var visibleFrames: [NSRect] = []
        for item in FormatToolbarLayout.canonicalItems {
            let btn = try #require(strip.button(for: item))
            #expect(!btn.isHidden)
            #expect(btn.refusesFirstResponder)
            #expect(!btn.acceptsFirstResponder)
            #expect(btn.accessibilityIdentifier() == item.accessibilityIdentifier)
            #expect(btn.frame.height == FormatToolbarMetrics.buttonHeight)
            #expect(FormatToolbarMetrics.barHeight - btn.frame.maxY >= 5.0)
            #expect(btn.frame.minX >= 0 && btn.frame.maxX <= 800)
            for existing in visibleFrames {
                #expect(!existing.intersects(btn.frame), "按钮帧重叠: \(existing) vs \(btn.frame)")
            }
            visibleFrames.append(btn.frame)
        }

        // 全部 25 项动作均能生成有效模板图标与本地化标题
        for action in MarkdownFormatAction.allActions {
            let img = action.iconImage()
            #expect(img.size.width > 0 && img.size.height > 0)
            #expect(!action.localizedTitle.isEmpty)
            #expect(!action.localizedTitle.localizedCaseInsensitiveContains("mermaid"))
        }

        // 标题下拉菜单结构：Paragraph + 分隔线 + Heading 1...6
        let headingMenu = strip.buildHeadingMenu()
        #expect(headingMenu.items.count == 8)
        #expect(headingMenu.items[1].isSeparatorItem)
        #expect(headingMenu.items[0].state == .on)

        // 缩窄至 380 pt：溢出按钮可见、无裁切无重叠、溢出菜单覆盖全部收折动作
        strip.frame = NSRect(x: 0, y: 0, width: 380, height: FormatToolbarMetrics.barHeight)
        strip.apply(
            context: .empty,
            isComposing: false,
            isEditingTableCell: false,
            isReadOnlyOrLocked: false,
            dark: true,
            increasedContrast: false,
            availableWidth: 380
        )
        strip.layoutSubtreeIfNeeded()
        #expect(!strip.overflowButtonView.isHidden)
        #expect(strip.overflowButtonView.frame.maxX <= 380)
        #expect(FormatToolbarMetrics.barHeight - strip.overflowButtonView.frame.maxY >= 5.0)
        let overflowMenu = strip.buildOverflowMenu()
        let nonSeparatorOverflowCount = overflowMenu.items.filter { !$0.isSeparatorItem }.count
        #expect(nonSeparatorOverflowCount == p380.overflowItems.count)
    }

    // MARK: - A2. 实时预览与源码模式全套变换、光标上下文与单步原生 Undo

    @Test func a2AllTwentyFiveActionsLivePreviewAndSourceModeWithSingleStepUndoAndDiskParity() async throws {
        for useSourceMode in [false, true] {
            let initial = "alpha beta\n"
            let f = try EditingTests.Fixture(initial)
            try await ready(f)
            if useSourceMode {
                f.document.sourceMode = true
                f.view.setSourceMode(true)
            }

            func resetBaseText(_ baseText: String, selection: NSRange) {
                f.view.window?.makeFirstResponder(f.view)
                let fullRange = NSRange(location: 0, length: f.view.textStorage?.length ?? 0)
                if f.view.shouldChangeText(in: fullRange, replacementString: baseText) {
                    f.view.textStorage?.beginEditing()
                    f.view.textStorage?.replaceCharacters(in: fullRange, with: baseText)
                    f.view.textStorage?.endEditing()
                    f.view.didChangeText()
                }
                f.view.undoManager?.removeAllActions()
                f.view.setSelectedRange(selection)
                f.view.editingCoordinator?.mediaSelectionChanged()
            }

            // 验证单步格式化、Rust 镜像一致、单步 Undo 还原与单步 Redo 重放
            func verifySingleStep(
                baseText: String,
                selection: NSRange,
                action: MarkdownFormatAction,
                expectation: (String, NSRange) -> Void
            ) async throws {
                resetBaseText(baseText, selection: selection)

                let applied = f.view.applyFormatAction(action)
                #expect(applied, "动作 \(action) 在 sourceMode=\(useSourceMode) 应成功应用")
                let afterText = f.view.string
                let afterSel = f.view.selectedRange()
                expectation(afterText, afterSel)
                #expect(try await f.text() == afterText, "动作 \(action) 后 Rust 会话镜像应与原生存储一致")
                #expect(f.view.undoManager?.canUndo == true)
                #expect(f.view.undoManager?.undoActionName == action.localizedTitle)

                // 单步 Undo 完整还原原文
                f.view.undoManager?.undo()
                #expect(f.view.string == baseText, "动作 \(action) 单步 Undo 应完整还原原文")
                #expect(try await f.text() == baseText)

                // 单步 Redo 完整重放
                f.view.undoManager?.redo()
                #expect(f.view.string == afterText, "动作 \(action) 单步 Redo 应完整重放")
                #expect(try await f.text() == afterText)
            }

            // 1. 标题 Heading1..Heading6 与 Paragraph
            let headingActions: [(MarkdownFormatAction, String)] = [
                (.heading1, "# "),
                (.heading2, "## "),
                (.heading3, "### "),
                (.heading4, "#### "),
                (.heading5, "##### "),
                (.heading6, "###### "),
            ]
            for (action, prefix) in headingActions {
                try await verifySingleStep(baseText: "Hello", selection: NSRange(location: 2, length: 0), action: action) { text, sel in
                    #expect(text == prefix + "Hello")
                    #expect(sel.location == prefix.utf16.count + 2)
                }
            }
            try await verifySingleStep(baseText: "## Heading", selection: NSRange(location: 5, length: 0), action: .paragraph) { text, _ in
                #expect(text == "Heading")
            }

            // 2. 6 项行内格式：选中包裹 + 二次点击去包裹
            let inlineSpecs: [(MarkdownFormatAction, String, String)] = [
                (.bold, "**", "**"),
                (.italic, "*", "*"),
                (.strikethrough, "~~", "~~"),
                (.highlight, "==", "=="),
                (.inlineCode, "`", "`"),
                (.inlineMath, "$", "$"),
            ]
            for (action, open, close) in inlineSpecs {
                try await verifySingleStep(baseText: "hello world", selection: NSRange(location: 0, length: 5), action: action) { text, sel in
                    #expect(text == "\(open)hello\(close) world")
                    #expect(sel == NSRange(location: open.utf16.count, length: 5))
                }
                // 直接从原生选区二次点击去包裹（不经过 Redo 重置选区）
                resetBaseText("hello world", selection: NSRange(location: 0, length: 5))
                #expect(f.view.applyFormatAction(action))
                #expect(f.view.string == "\(open)hello\(close) world")
                #expect(f.view.selectedRange() == NSRange(location: open.utf16.count, length: 5))
                let unwrapped = f.view.applyFormatAction(action)
                #expect(unwrapped)
                #expect(f.view.string == "hello world")
                #expect(try await f.text() == "hello world")
            }

            // 空选区点击插入空分隔符，二次点击消除
            resetBaseText("hello world", selection: NSRange(location: 5, length: 0))
            #expect(f.view.applyFormatAction(.bold))
            #expect(f.view.string == "hello**** world")
            #expect(f.view.selectedRange() == NSRange(location: 7, length: 0))
            #expect(f.view.applyFormatAction(.bold))
            #expect(f.view.string == "hello world")

            // 3. 2 项链接：Link 与 Wikilink
            try await verifySingleStep(baseText: "docs", selection: NSRange(location: 0, length: 4), action: .link) { text, sel in
                #expect(text == "[docs]()")
                #expect(sel == NSRange(location: 7, length: 0))
            }
            try await verifySingleStep(baseText: "Topic", selection: NSRange(location: 0, length: 5), action: .wikilink) { text, sel in
                #expect(text == "[[Topic]]")
                #expect(sel == NSRange(location: 2, length: 5))
            }

            // 4. 4 项列表与引用
            try await verifySingleStep(baseText: "item", selection: NSRange(location: 2, length: 0), action: .unorderedList) { text, _ in
                #expect(text == "- item")
            }
            try await verifySingleStep(baseText: "item", selection: NSRange(location: 2, length: 0), action: .orderedList) { text, _ in
                #expect(text == "1. item")
            }
            try await verifySingleStep(baseText: "item", selection: NSRange(location: 2, length: 0), action: .taskList) { text, _ in
                #expect(text == "- [ ] item")
            }
            try await verifySingleStep(baseText: "quote", selection: NSRange(location: 2, length: 0), action: .blockquote) { text, _ in
                #expect(text == "> quote")
            }

            // 5. 6 项块级插入
            try await verifySingleStep(baseText: "note", selection: NSRange(location: 0, length: 4), action: .callout) { text, _ in
                #expect(text.hasPrefix("> [!note]\n> note"))
            }
            try await verifySingleStep(baseText: "let x = 1", selection: NSRange(location: 0, length: 9), action: .codeBlock) { text, _ in
                #expect(text.contains("```") && text.contains("let x = 1"))
            }
            try await verifySingleStep(baseText: "a + b", selection: NSRange(location: 0, length: 5), action: .blockMath) { text, _ in
                #expect(text.contains("$$\na + b\n$$"))
            }
            try await verifySingleStep(baseText: "intro", selection: NSRange(location: 5, length: 0), action: .table) { text, _ in
                #expect(text.contains("|  |  |") && text.contains("| --- | --- |"))
            }
            try await verifySingleStep(baseText: "intro", selection: NSRange(location: 5, length: 0), action: .diagram) { text, sel in
                #expect(text.contains("```mermaid") && text.contains("A --> B"))
                let selectedText = (text as NSString).substring(with: sel)
                #expect(selectedText == "A --> B")
            }
            try await verifySingleStep(baseText: "intro", selection: NSRange(location: 5, length: 0), action: .horizontalRule) { text, _ in
                #expect(text.contains("\n\n---\n"))
            }

            // 磁盘落盘字节一致校验
            await f.document.saveNow()
            let onDisk = try String(contentsOf: f.vault.appendingPathComponent(f.path), encoding: .utf8)
            #expect(onDisk == f.view.string)
            #expect(try await f.text() == onDisk)
            await f.close()
        }
    }

    @Test func a2BackgroundDebouncedContextTrackingTabIsolationAndUnicodeEmojiSafety() async throws {
        let sourceA = """
        ## 二级标题
        正文含 **加粗** 与 *斜体* 和 `代码`
        - 无序条目
        - [ ] 任务条目
        > 引用句子

        > [!note]
        > 提示正文
        """
        let sourceB = "普通段落\n"

        let fA = try EditingTests.Fixture(sourceA, path: "docA.md")
        let fB = try EditingTests.Fixture(sourceB, path: "docB.md")
        try await ready(fA)
        try await ready(fB)

        let nsA = sourceA as NSString

        // 1. 标题激活态
        let h2 = nsA.range(of: "二级标题")
        fA.view.setSelectedRange(NSRange(location: h2.location + 1, length: 0))
        #expect(try await waitForCondition { fA.document.formatToolbarState.context.headingLevel == 2 })
        #expect(fA.document.formatToolbarState.headingTriggerLabel == "H2")
        #expect(fA.document.formatToolbarState.isActive(.heading2))

        // 文档 B 状态完全隔离（不串态）
        #expect(fB.document.formatToolbarState.context.headingLevel == 0)
        #expect(!fB.document.formatToolbarState.isActive(.heading2))

        // 2. 行内加粗激活态
        let boldWord = nsA.range(of: "加粗")
        fA.view.setSelectedRange(NSRange(location: boldWord.location + 1, length: 0))
        #expect(try await waitForCondition { fA.document.formatToolbarState.context.bold })
        #expect(fA.document.formatToolbarState.isActive(.bold))
        #expect(!fA.document.formatToolbarState.isActive(.italic))

        // 3. 无序列表、任务列表、引用、提示框激活态
        let ul = nsA.range(of: "无序条目")
        fA.view.setSelectedRange(NSRange(location: ul.location + 1, length: 0))
        #expect(try await waitForCondition { fA.document.formatToolbarState.context.unorderedList })
        #expect(!fA.document.formatToolbarState.context.taskList)

        let task = nsA.range(of: "任务条目")
        fA.view.setSelectedRange(NSRange(location: task.location + 1, length: 0))
        #expect(try await waitForCondition { fA.document.formatToolbarState.context.taskList })
        #expect(!fA.document.formatToolbarState.context.unorderedList)

        let quote = nsA.range(of: "引用句子")
        fA.view.setSelectedRange(NSRange(location: quote.location + 1, length: 0))
        #expect(try await waitForCondition { fA.document.formatToolbarState.context.blockquote })
        #expect(!fA.document.formatToolbarState.context.callout)

        let callout = nsA.range(of: "提示正文")
        fA.view.setSelectedRange(NSRange(location: callout.location + 1, length: 0))
        #expect(try await waitForCondition { fA.document.formatToolbarState.context.callout })
        #expect(!fA.document.formatToolbarState.context.blockquote)

        // 4. 中英混排与多 UTF-16 代理对 Emoji 选区格式变换零偏移错位
        let unicodeText = "前文😀家庭👨‍👩‍👧‍👦中文"
        let fU = try EditingTests.Fixture(unicodeText, path: "emoji.md")
        try await ready(fU)
        let nsU = unicodeText as NSString
        let target = nsU.range(of: "家庭👨‍👩‍👧‍👦")
        fU.view.setSelectedRange(target)
        #expect(fU.view.applyFormatAction(.bold))
        #expect(fU.view.string == "前文😀**家庭👨‍👩‍👧‍👦**中文")
        let selectedAfter = (fU.view.string as NSString).substring(with: fU.view.selectedRange())
        #expect(selectedAfter == "家庭👨‍👩‍👧‍👦")
        #expect(try await fU.text() == fU.view.string)
        fU.view.undoManager?.undo()
        #expect(fU.view.string == unicodeText)
        #expect(try await fU.text() == unicodeText)
        await fU.close()
        await fA.close()
        await fB.close()
    }

    // MARK: - A3. 保护守卫、IME 冻结、可视化表格格内联动、快捷键与双窗一致性

    @Test func a3ProtectionGuardsReadOnlyLocksAndIMECompositionFreeze() async throws {
        let source = """
        ---
        title: Guard
        ---
        普通正文行

        ```swift
        let answer = 42
        ```

        ```mermaid
        flowchart TD
            A --> B
        ```

        $$
        E = mc^2
        $$
        """
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let ns = source as NSString

        // 1. Frontmatter / 代码块 / Mermaid / 块级公式全部触发 formattingDisabled
        let protectedSnippets = ["title: Guard", "let answer = 42", "A --> B", "E = mc^2"]
        for snippet in protectedSnippets {
            let range = ns.range(of: snippet)
            try #require(range.location != NSNotFound)
            f.view.setSelectedRange(NSRange(location: range.location + 1, length: 0))
            let disabledReady = try await waitForCondition {
                f.document.formatToolbarState.context.formattingDisabled
            }
            #expect(disabledReady, "光标在 \(snippet) 内应触发 formattingDisabled")
            for action in MarkdownFormatAction.allActions {
                #expect(!f.document.formatToolbarState.isEnabled(action))
            }
            let before = f.view.string
            #expect(!f.view.applyFormatAction(.bold))
            #expect(!f.view.applyFormatAction(.heading1))
            #expect(f.view.string == before)
        }

        // 2. 光标移回普通正文行后恢复启用
        let prose = ns.range(of: "普通正文行")
        f.view.setSelectedRange(NSRange(location: prose.location, length: prose.length))
        #expect(try await waitForCondition { !f.document.formatToolbarState.context.formattingDisabled })
        #expect(f.document.formatToolbarState.isEnabled(.bold))
        #expect(f.document.formatToolbarState.isEnabled(.heading2))

        // 3. 只读 / 恢复态 / knowledgeRenameLocked / knowledgeLocked 全部禁用
        f.document.readOnlyReason = "readonly.no_write_permission"
        #expect(f.document.formatToolbarState.isReadOnlyOrLocked)
        #expect(!f.document.formatToolbarState.isEnabled(.bold))
        #expect(!f.view.applyFormatAction(.bold))
        f.document.readOnlyReason = nil

        f.document.issue = .recovery
        #expect(f.document.formatToolbarState.isReadOnlyOrLocked)
        #expect(!f.document.formatToolbarState.isEnabled(.bold))
        #expect(!f.view.applyFormatAction(.bold))
        f.document.issue = .none

        f.document.knowledgeRenameLocked = true
        #expect(f.document.formatToolbarState.isReadOnlyOrLocked)
        #expect(!f.document.formatToolbarState.isEnabled(.bold))
        #expect(!f.view.applyFormatAction(.bold))
        f.document.knowledgeRenameLocked = false

        f.document.externalFormatLocked = true
        #expect(f.document.formatToolbarState.isReadOnlyOrLocked)
        #expect(!f.document.formatToolbarState.isEnabled(.bold))
        f.document.externalFormatLocked = false
        #expect(!f.document.formatToolbarState.isReadOnlyOrLocked)

        // 4. 中文 IME 组合态冻结后台查询、即时禁用工具栏且零破坏 markedRange
        let queriesBeforeIME = f.coordinator.formatContextQueryCount
        f.view.setSelectedRange(NSRange(location: prose.location, length: 0))
        f.view.setMarkedText(
            "zhongwen",
            selectedRange: NSRange(location: 8, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0)
        )
        #expect(f.view.hasMarkedText())
        #expect(f.document.formatToolbarState.isComposing)
        for action in MarkdownFormatAction.allActions {
            #expect(!f.document.formatToolbarState.isEnabled(action))
        }
        let markedBefore = f.view.markedRange()
        #expect(!f.view.applyFormatAction(.bold))
        #expect(f.view.markedRange() == markedBefore)
        try await Task.sleep(for: .milliseconds(90))
        #expect(f.coordinator.formatContextQueryCount == queriesBeforeIME, "IME 组合态期间应冻结后台上下文查询")

        // 提交组合输入后恢复正常
        f.view.insertText("中文", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(!f.view.hasMarkedText())
        #expect(!f.document.formatToolbarState.isComposing)
        #expect(f.document.formatToolbarState.isEnabled(.bold))
        await f.close()
    }

    @Test func a3TableCellInlineEditingZeroFocusLossRealWindowClickAndLocalUndo() async throws {
        let source = """
        # 表格联动测试

        | 名称 | 说明 |
        | --- | --- |
        | Alpha | Beta |

        尾行文本
        """
        let f = try EditingTests.Fixture(source)
        try await ready(f)

        // 将工具栏控件条挂入同一真实 NSWindow，验证点击期间不抢占 TableCellEditorTextView 焦点
        let hostContent = NSView(frame: NSRect(x: 0, y: 0, width: 760, height: 540))
        f.scroll.removeFromSuperview()
        f.scroll.frame = NSRect(x: 0, y: FormatToolbarMetrics.barHeight, width: 760, height: 540 - FormatToolbarMetrics.barHeight)
        let strip = FormatToolbarStripView(frame: NSRect(x: 0, y: 0, width: 760, height: FormatToolbarMetrics.barHeight))
        strip.onAction = { action in
            _ = f.view.applyFormatAction(action)
        }
        hostContent.addSubview(f.scroll)
        hostContent.addSubview(strip)
        f.window.contentView = hostContent
        f.layoutHost()

        // 将光标置于文末，等待表格渲染为可视化 MediaView
        f.view.setSelectedRange(NSRange(location: f.view.sourceUTF16Length, length: 0))
        f.view.editingCoordinator?.mediaSelectionChanged()
        f.layoutHost()
        let mediaReady = try await waitForCondition(timeoutMilliseconds: 3000) {
            f.view.mediaViews.contains { $0.tableCanvas != nil }
        }
        try #require(mediaReady, "可视化表格未完成挂载")
        let mediaView = try #require(f.view.mediaViews.first { $0.tableCanvas != nil })

        // 进入第 1 行第 0 列（"Alpha"）格内编辑
        f.view.tableEditor.beginEditing(mediaView: mediaView, row: 1, column: 0)
        #expect(f.view.tableEditor.isActive)
        let cellEditor = f.view.tableEditor.cellEditor
        #expect(f.window.firstResponder === cellEditor)

        // 等待后台格式上下文同步
        let tableCtxReady = try await waitForCondition {
            let s = f.document.formatToolbarState
            return s.isEditingTableCell && s.context.table && s.context.blockFormattingDisabled && !s.context.formattingDisabled
        }
        #expect(tableCtxReady)

        // 验证精细权限：8 项行内启用，17 项块级禁用
        for action in MarkdownFormatAction.allActions {
            #expect(f.document.formatToolbarState.isEnabled(action) == action.isInlineAction,
                    "表格格内编辑态动作 \(action) 启用态不符预期")
        }

        // 同步工具栏按钮状态并执行真实 NSWindow 鼠标点击与按钮点击
        strip.apply(
            context: f.document.formatToolbarState.context,
            isComposing: false,
            isEditingTableCell: true,
            isReadOnlyOrLocked: false,
            dark: false,
            increasedContrast: false,
            availableWidth: 760
        )
        strip.layoutSubtreeIfNeeded()

        // 选中 "Alpha"
        cellEditor.setSelectedRange(NSRange(location: 0, length: 5))

        // 先模拟真实鼠标点击工具栏空白区域，确保不触发 cellEditor.resignFirstResponder()
        let emptyWinPt = strip.convert(NSPoint(x: 4, y: 18), to: nil)
        let emptyDown = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown,
            location: emptyWinPt,
            modifierFlags: [],
            timestamp: 0,
            windowNumber: f.window.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: 1,
            pressure: 1
        ))
        let emptyUp = try #require(NSEvent.mouseEvent(
            with: .leftMouseUp,
            location: emptyWinPt,
            modifierFlags: [],
            timestamp: 0.01,
            windowNumber: f.window.windowNumber,
            context: nil,
            eventNumber: 1,
            clickCount: 1,
            pressure: 0
        ))
        f.window.sendEvent(emptyDown)
        f.window.sendEvent(emptyUp)
        #expect(f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === cellEditor)

        // 点击「粗体」按钮（校验真实 NSWindow 命中、全链拒收 firstResponder，并用 sendAction 避免无头宿主模态追踪副作用）
        let boldBtn = try #require(strip.button(for: .action(.bold)))
        #expect(boldBtn.isEnabled)
        let boldCenterInWindow = boldBtn.convert(NSPoint(x: boldBtn.bounds.midX, y: boldBtn.bounds.midY), to: nil)
        #expect(hostContent.hitTest(boldCenterInWindow) === boldBtn)
        #expect(!boldBtn.acceptsFirstResponder)
        #expect(boldBtn.refusesFirstResponder)
        #expect(!boldBtn.canBecomeKeyView)
        #expect(!boldBtn.becomeFirstResponder())
        #expect(f.window.firstResponder === cellEditor)
        #expect(boldBtn.sendAction(boldBtn.action, to: boldBtn.target))
        #expect(cellEditor.string == "**Alpha**")
        #expect(cellEditor.selectedRange() == NSRange(location: 2, length: 5))
        #expect(f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === cellEditor)

        // 单元格内上下文同步反映 bold == true
        let boldActive = try await waitForCondition { f.document.formatToolbarState.context.bold }
        #expect(boldActive)

        // 点击禁用的块级按钮（标题/表格/代码块）为安全空操作且不失焦
        let tableBtn = try #require(strip.button(for: .action(.table)))
        #expect(!tableBtn.isEnabled)
        #expect(!tableBtn.acceptsFirstResponder)
        #expect(!tableBtn.becomeFirstResponder())
        #expect(!f.view.applyFormatAction(.table))
        #expect(!f.view.applyFormatAction(.heading1))
        #expect(!f.view.applyFormatAction(.codeBlock))
        #expect(cellEditor.string == "**Alpha**")
        #expect(f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === cellEditor)

        // 单步 localUndoManager 撤销还原单元格内容
        #expect(cellEditor.localUndoManager.canUndo)
        cellEditor.localUndoManager.undo()
        #expect(cellEditor.string == "Alpha")
        #expect(f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === cellEditor)

        // 再验证行内代码
        cellEditor.setSelectedRange(NSRange(location: 0, length: 5))
        let codeBtn = try #require(strip.button(for: .action(.inlineCode)))
        #expect(codeBtn.sendAction(codeBtn.action, to: codeBtn.target))
        #expect(cellEditor.string == "`Alpha`")
        #expect(f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === cellEditor)
        cellEditor.localUndoManager.undo()
        #expect(cellEditor.string == "Alpha")
        await f.close()
    }

    @Test func a3KeyboardShortcutsCmdBAndCmdIAndStandaloneDualWindowConsistency() async throws {
        // 1. 可编辑 Markdown 主编辑器 ⌘B / ⌘I 生效且单步可撤销
        let fMd = try EditingTests.Fixture("hello world", path: "shortcut.md")
        try await ready(fMd)
        fMd.window.makeFirstResponder(fMd.view)
        fMd.view.setSelectedRange(NSRange(location: 0, length: 5))

        #expect(fMd.view.performKeyEquivalent(with: try keyEvent(characters: "b", modifiers: .command, window: fMd.window)))
        #expect(fMd.view.string == "**hello** world")
        fMd.view.undoManager?.undo()
        #expect(fMd.view.string == "hello world")

        fMd.view.setSelectedRange(NSRange(location: 0, length: 5))
        #expect(fMd.view.performKeyEquivalent(with: try keyEvent(characters: "i", modifiers: .command, window: fMd.window)))
        #expect(fMd.view.string == "*hello* world")
        fMd.view.undoManager?.undo()
        #expect(fMd.view.string == "hello world")

        // 带额外修饰键（如 ⌥⌘I）不得被 ⌘I 抢占
        #expect(!fMd.view.performKeyEquivalent(with: try keyEvent(characters: "i", modifiers: [.option, .command], window: fMd.window)))
        #expect(fMd.view.string == "hello world")

        // 2. 阅读态与伴随纯文本（.toml）上 ⌘B / ⌘I 不改文档
        fMd.view.isReading = true
        _ = fMd.view.performKeyEquivalent(with: try keyEvent(characters: "b", modifiers: .command, window: fMd.window))
        #expect(fMd.view.string == "hello world")
        fMd.view.isReading = false
        await fMd.close()

        let fToml = try EditingTests.Fixture("title = \"demo\"\n", path: "settings.toml")
        try await ready(fToml)
        fToml.window.makeFirstResponder(fToml.view)
        fToml.view.setSelectedRange(NSRange(location: 0, length: 5))
        _ = fToml.view.performKeyEquivalent(with: try keyEvent(characters: "b", modifiers: .command, window: fToml.window))
        _ = fToml.view.performKeyEquivalent(with: try keyEvent(characters: "i", modifiers: .command, window: fToml.window))
        #expect(fToml.view.string == "title = \"demo\"\n")
        await fToml.close()

        // 3. 表格格内编辑器 ⌘B / ⌘I 原位生效且单步可撤销
        let fTable = try EditingTests.Fixture("| Col |\n| --- |\n| Word |\n\nend\n", path: "tbl.md")
        try await ready(fTable)
        fTable.view.setSelectedRange(NSRange(location: fTable.view.sourceUTF16Length, length: 0))
        fTable.view.editingCoordinator?.mediaSelectionChanged()
        fTable.layoutHost()
        let tableReady = try await waitForCondition(timeoutMilliseconds: 3000) {
            fTable.view.mediaViews.contains { $0.tableCanvas != nil }
        }
        try #require(tableReady)
        let tableMedia = try #require(fTable.view.mediaViews.first { $0.tableCanvas != nil })
        fTable.view.tableEditor.beginEditing(mediaView: tableMedia, row: 1, column: 0)
        let cell = fTable.view.tableEditor.cellEditor
        cell.setSelectedRange(NSRange(location: 0, length: 4))
        #expect(cell.performKeyEquivalent(with: try keyEvent(characters: "b", modifiers: .command, window: fTable.window)))
        #expect(cell.string == "**Word**")
        #expect(fTable.view.tableEditor.isActive)
        cell.localUndoManager.undo()
        #expect(cell.string == "Word")
        cell.setSelectedRange(NSRange(location: 0, length: 4))
        #expect(cell.performKeyEquivalent(with: try keyEvent(characters: "i", modifiers: .command, window: fTable.window)))
        #expect(cell.string == "*Word*")
        cell.localUndoManager.undo()
        #expect(cell.string == "Word")
        await fTable.close()

        // 4. 单文件轻量窗（StandaloneDocumentController + StandaloneWindowView）双窗一致性
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m25-standalone-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let core = try WorkspaceCore.inDirectories(
            config: tempDir.appendingPathComponent("config").path,
            cache: tempDir.appendingPathComponent("cache").path
        )

        // Markdown 单文件轻量窗：编辑态展示底部工具栏并正常执行格式变换
        let mdURL = tempDir.appendingPathComponent("single.md")
        try Data("Standalone text\n".utf8).write(to: mdURL)
        let mdSession = try core.openStandaloneDocument(path: mdURL.path)
        let mdDoc = NoteDocument(
            io: DocumentIO(session: mdSession, url: mdURL),
            initial: try mdSession.initial(),
            prepareSourceStyles: true,
            standaloneDisplayPath: mdURL.path
        )
        mdDoc.reading = false
        let mdController = StandaloneDocumentController(
            core: core,
            displayPath: mdURL.path,
            canonicalPath: mdSession.canonicalPath(),
            parentDir: mdSession.parentDir(),
            document: mdDoc
        )
        let mdWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 620, height: 500),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        mdWindow.isReleasedWhenClosed = false
        mdController.window = mdWindow
        let mdHosting = NSHostingView(rootView: StandaloneWindowView(controller: mdController))
        mdHosting.frame = NSRect(x: 0, y: 0, width: 620, height: 500)
        mdWindow.contentView = mdHosting
        TestWindowSupport.present(mdWindow)
        mdHosting.layoutSubtreeIfNeeded()
        defer {
            mdWindow.contentView = nil
            mdWindow.orderOut(nil)
            mdWindow.close()
        }

        let mdMounted = try await waitForCondition(timeoutMilliseconds: 3000) {
            mdDoc.mountedTextView != nil && mdDoc.mountedTextView?.isEditable == true
        }
        #expect(mdMounted)
        let mdStrip = findFirst(FormatToolbarStripView.self, in: mdHosting)
        #expect(mdStrip != nil, "Markdown 单文件轻量窗编辑态应挂载底部格式工具栏")
        let mdView = try #require(mdDoc.mountedTextView)
        mdView.setSelectedRange(NSRange(location: 0, length: 10))
        #expect(mdView.applyFormatAction(.bold))
        #expect(mdView.string == "**Standalone** text\n")
        await mdDoc.saveNow()
        #expect(try String(contentsOf: mdURL, encoding: .utf8) == "**Standalone** text\n")
        await mdController.stopWatchingAndWait()
        mdDoc.stopForShutdown()

        // 纯文本（.toml）单文件轻量窗：隐藏底部格式工具栏
        let tomlURL = tempDir.appendingPathComponent("config.toml")
        try Data("key = \"value\"\n".utf8).write(to: tomlURL)
        let tomlSession = try core.openStandaloneDocument(path: tomlURL.path)
        let tomlDoc = NoteDocument(
            io: DocumentIO(session: tomlSession, url: tomlURL),
            initial: try tomlSession.initial(),
            prepareSourceStyles: true,
            standaloneDisplayPath: tomlURL.path
        )
        tomlDoc.reading = false
        let tomlController = StandaloneDocumentController(
            core: core,
            displayPath: tomlURL.path,
            canonicalPath: tomlSession.canonicalPath(),
            parentDir: tomlSession.parentDir(),
            document: tomlDoc
        )
        let tomlWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 620, height: 500),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        tomlWindow.isReleasedWhenClosed = false
        tomlController.window = tomlWindow
        let tomlHosting = NSHostingView(rootView: StandaloneWindowView(controller: tomlController))
        tomlHosting.frame = NSRect(x: 0, y: 0, width: 620, height: 500)
        tomlWindow.contentView = tomlHosting
        TestWindowSupport.present(tomlWindow)
        tomlHosting.layoutSubtreeIfNeeded()
        defer {
            tomlWindow.contentView = nil
            tomlWindow.orderOut(nil)
            tomlWindow.close()
        }

        let tomlMounted = try await waitForCondition(timeoutMilliseconds: 3000) {
            tomlDoc.mountedTextView != nil
        }
        #expect(tomlMounted)
        let tomlStrip = findFirst(FormatToolbarStripView.self, in: tomlHosting)
        #expect(tomlStrip == nil, "纯文本（.toml）单文件轻量窗应隐藏底部格式工具栏")
        await tomlController.stopWatchingAndWait()
        tomlDoc.stopForShutdown()
    }
}
