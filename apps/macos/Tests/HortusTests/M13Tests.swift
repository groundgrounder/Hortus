import AppKit
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M13Tests {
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

    // MARK: - A1：只读→编辑锚点精准保位

    private static let longRichDocument: String = {
        var lines: [String] = ["# 长文档锚点测试", ""]
        for i in 1...35 {
            lines.append("第 \(i) 段正文：用于验证只读阅读模式切入编辑模式后，视口准确停留在原阅读位置附近而不会跳回文件顶端。")
            lines.append("")
        }
        lines.append("## 中部表格与公式")
        lines.append("")
        lines.append("| 列一 | 列二 | 说明 |")
        lines.append("| --- | --- | --- |")
        lines.append("| 表格行一 | Alpha | 居中内容 |")
        lines.append("| 表格行二 | Beta | 更多说明文字 |")
        lines.append("| 表格行三 | Gamma | 尾行内容 |")
        lines.append("")
        lines.append("$$")
        lines.append("\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}")
        lines.append("$$")
        lines.append("")
        lines.append("```mermaid")
        lines.append("flowchart LR")
        lines.append("    A[阅读定位] --> B[切入编辑]")
        lines.append("    B --> C[样式应用]")
        lines.append("    C --> D[媒体落稳]")
        lines.append("```")
        lines.append("")
        for i in 36...80 {
            lines.append("下半段第 \(i) 段：继续铺开足够高度，以便验证滚动至中部与接近底部时切入编辑模式的保锚表现。")
            lines.append("")
        }
        lines.append("## 文末小结")
        lines.append("")
        lines.append("这里是接近底部的目标段落，切换后应稳定保持在编辑视口内。")
        lines.append("")
        return lines.joined(separator: "\n")
    }()

    private func makeEditingSurfaceAndAttach(
        document: NoteDocument,
        path: String,
        vault: String,
        service: DiagramService,
        core: WorkspaceCore,
        window: NSWindow,
        attachAfterReload: Bool
    ) async throws -> (DiagramScrollView, DiagramTextView, NoteText.EditorCoordinator) {
        let scroll = DiagramScrollView(frame: attachAfterReload ? .zero : window.contentView?.bounds ?? NSRect(x: 0, y: 0, width: 820, height: 560))
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        let view = DiagramTextView(diagramLayout: true)
        view.isSelectable = true
        view.isRichText = false
        view.allowsUndo = true
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.textContainerInset = NSSize(width: 30, height: 24)
        view.textContainer?.lineFragmentPadding = 0
        view.textContainer?.widthTracksTextView = true
        view.autoresizingMask = [.width]
        scroll.documentView = view
        let coordinator = NoteText.EditorCoordinator()
        coordinator.view = view
        view.editingCoordinator = coordinator

        if !attachAfterReload {
            window.contentView = scroll
            window.layoutIfNeeded()
        }

        coordinator.update(NoteText(
            text: document.text,
            path: path,
            vault: vault,
            fontSize: 15,
            service: service,
            core: core,
            document: document,
            remember: { _, _ in }
        ))

        if attachAfterReload {
            // 模拟 SwiftUI 创建编辑表面时 reload() 发生在 window == nil / 视口零尺寸阶段，随后才挂入窗口。
            try await Task.sleep(for: .milliseconds(30))
            scroll.frame = NSRect(x: 0, y: 0, width: 820, height: 560)
            window.contentView = scroll
            window.makeKeyAndOrderFront(nil)
            window.orderFrontRegardless()
            window.makeKey()
            window.contentView?.layoutSubtreeIfNeeded()
            scroll.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
        }

        for _ in 0..<600 {
            window.contentView?.layoutSubtreeIfNeeded()
            scroll.layoutSubtreeIfNeeded()
            if !view.diagramPending && !coordinator.styling.pending && view.isEditable
                && view.layoutRenderCount > 0 && coordinator.styling.applications > 0 {
                break
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(!view.diagramPending)
        #expect(!coordinator.styling.pending)
        return (scroll, view, coordinator)
    }

    private func fragmentRect(in view: DiagramTextView, at offset: Int) -> CGRect? {
        guard let manager = view.textLayoutManager, let content = manager.textContentManager else { return nil }
        let clamped = min(max(0, offset), view.sourceUTF16Length)
        guard let location = content.location(content.documentRange.location, offsetBy: clamped) else { return nil }
        let resolved: any NSTextLocation
        if manager.textLayoutFragment(for: location) != nil {
            resolved = location
        } else if let block = view.blocks.first(where: { NSLocationInRange(clamped, $0.range) }),
                  let head = content.location(content.documentRange.location, offsetBy: block.range.location) {
            resolved = head
        } else if let media = view.mediaBlocks.first(where: { NSLocationInRange(clamped, $0.range) }),
                  let head = content.location(content.documentRange.location, offsetBy: media.range.location) {
            resolved = head
        } else {
            resolved = location
        }
        guard let fragment = manager.textLayoutFragment(for: resolved) else { return nil }
        return fragment.layoutFragmentFrame.offsetBy(dx: view.textContainerInset.width, dy: view.textContainerInset.height)
    }

    @Test func readToEditMiddleAndBottomPreserveAnchorAcrossAsyncStylesAndMedia() async throws {
        let source = Self.longRichDocument
        let reading = try ReadingTests.Fixture(source)
        reading.view.minimumDocumentHeightForTesting = 0
        try await reading.start(mathService: MathTests.service())
        let ns = source as NSString

        // 1. 阅读视口滚动至中部（表格/图块附近），验证切入编辑后不跳顶且目标字符在可视区内。
        let middleRange = ns.range(of: "## 中部表格与公式")
        try #require(middleRange.location != NSNotFound)
        reading.coordinator.reveal(source: middleRange.location)
        reading.editing.layoutHost()
        let middlePos = try #require(reading.coordinator.visibleInsertionPosition())
        let middleSource = try #require(reading.coordinator.sourcePosition(at: middlePos))
        #expect(middleSource > 200)

        reading.document.sourceAnchor = middleSource
        reading.document.sourceSelectionLength = 0
        reading.coordinator.detach()

        let editWindow1 = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 820, height: 560),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        editWindow1.isReleasedWhenClosed = false
        defer { editWindow1.close() }
        let (scroll1, editView1, coord1) = try await makeEditingSurfaceAndAttach(
            document: reading.document,
            path: reading.editing.path,
            vault: reading.editing.vault.path,
            service: reading.editing.service,
            core: reading.editing.core,
            window: editWindow1,
            attachAfterReload: true
        )
        #expect(scroll1.contentView.bounds.origin.y > 200)
        #expect(editView1.selectedRange() == NSRange(location: middleSource, length: 0))
        let midRect = try #require(fragmentRect(in: editView1, at: middleSource))
        #expect(editView1.visibleRect.intersects(midRect))
        #expect(!coord1.hasPendingInitialAnchor)
        coord1.detach()

        // 2. 接近底部锚点同样精准保位。
        let bottomRange = ns.range(of: "## 文末小结")
        try #require(bottomRange.location != NSNotFound)
        reading.document.sourceAnchor = bottomRange.location
        reading.document.sourceSelectionLength = 0
        let editWindow2 = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 820, height: 560),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        editWindow2.isReleasedWhenClosed = false
        defer { editWindow2.close() }
        let (scroll2, editView2, coord2) = try await makeEditingSurfaceAndAttach(
            document: reading.document,
            path: reading.editing.path,
            vault: reading.editing.vault.path,
            service: reading.editing.service,
            core: reading.editing.core,
            window: editWindow2,
            attachAfterReload: true
        )
        #expect(scroll2.contentView.bounds.origin.y > scroll1.contentView.bounds.origin.y)
        #expect(editView2.selectedRange() == NSRange(location: bottomRange.location, length: 0))
        let botRect = try #require(fragmentRect(in: editView2, at: bottomRange.location))
        #expect(editView2.visibleRect.intersects(botRect))
        #expect(!coord2.hasPendingInitialAnchor)
        coord2.detach()

        await reading.close()
    }

    @Test func readingAnchorReturnsNonZeroSourceWhenViewportTopIsOnTableMathOrDiagram() async throws {
        let source = Self.longRichDocument
        let reading = try ReadingTests.Fixture(source)
        reading.view.minimumDocumentHeightForTesting = 0
        try await reading.start(mathService: MathTests.service())
        let scroll = reading.editing.scroll
        let clip = scroll.contentView

        // 先滚动至中部区域，使表格、公式与 Mermaid 图块挂载到视口内，再分别把视口顶端对准三个块内部。
        let section = (source as NSString).range(of: "## 中部表格与公式")
        try #require(section.location != NSNotFound)
        reading.coordinator.reveal(source: section.location)
        reading.editing.layoutHost()

        // 视口顶部恰好落在表格块内部。
        let tableView = try #require(reading.view.mediaViews.first { !$0.isHidden })
        clip.scroll(to: CGPoint(x: 0, y: tableView.frame.minY + 12))
        scroll.reflectScrolledClipView(clip)
        reading.editing.layoutHost()
        let tablePos = try #require(reading.coordinator.visibleInsertionPosition())
        let tableSource = try #require(reading.coordinator.sourcePosition(at: tablePos))
        #expect(tableSource > 200)

        // 视口顶部恰好落在块级公式内部。
        let mathRange = (source as NSString).range(of: "$$")
        try #require(mathRange.location != NSNotFound)
        reading.coordinator.reveal(source: mathRange.location)
        reading.editing.layoutHost()
        let mathView = try #require(reading.view.mathViews.first { !$0.isHidden })
        clip.scroll(to: CGPoint(x: 0, y: mathView.frame.minY + 8))
        scroll.reflectScrolledClipView(clip)
        reading.editing.layoutHost()
        let mathPos = try #require(reading.coordinator.visibleInsertionPosition())
        let mathSource = try #require(reading.coordinator.sourcePosition(at: mathPos))
        #expect(mathSource > tableSource)

        // 视口顶部恰好落在 Mermaid 图块内部。
        let mermaidRange = (source as NSString).range(of: "```mermaid")
        try #require(mermaidRange.location != NSNotFound)
        reading.coordinator.reveal(source: mermaidRange.location)
        reading.editing.layoutHost()
        let diagramView = try #require(reading.view.diagramViews.values.first { !$0.isHidden })
        clip.scroll(to: CGPoint(x: 0, y: diagramView.frame.minY + 12))
        scroll.reflectScrolledClipView(clip)
        reading.editing.layoutHost()
        let diagramPos = try #require(reading.coordinator.visibleInsertionPosition())
        let diagramSource = try #require(reading.coordinator.sourcePosition(at: diagramPos))
        #expect(diagramSource > mathSource)

        await reading.close()
    }

    @Test func manualScrollCancelsPendingInitialAnchorAndNeverPullsBack() async throws {
        let source = Self.longRichDocument
        let f = try EditingTests.Fixture(source)
        f.view.minimumDocumentHeightForTesting = 0
        let target = (source as NSString).range(of: "## 文末小结").location
        f.document.sourceAnchor = target
        f.document.sourceSelectionLength = 0

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 820, height: 560),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let (scroll, view, coord) = try await makeEditingSurfaceAndAttach(
            document: f.document,
            path: f.path,
            vault: f.vault.path,
            service: f.service,
            core: f.core,
            window: window,
            attachAfterReload: false
        )
        #expect(scroll.contentView.bounds.origin.y > 400)

        // 用户手动滚回靠近顶部后，触发样式与媒体刷新也不得再拉回旧锚点。
        let manualY: CGFloat = 32
        scroll.contentView.scroll(to: CGPoint(x: 0, y: manualY))
        scroll.reflectScrolledClipView(scroll.contentView)
        coord.userDidInteract()
        coord.schedule(force: true)
        try await Task.sleep(for: .milliseconds(200))
        for _ in 0..<200 where view.diagramPending || coord.styling.pending {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(abs(scroll.contentView.bounds.origin.y - manualY) < 5)
        #expect(!coord.hasPendingInitialAnchor)
        coord.detach()
        await f.close()
    }

    // MARK: - A2：列表悬挂缩进与 Typora 风格行距段距

    private func verifyHangingIndent(in view: DiagramTextView, lineContaining needle: String, firstBodyToken: String) throws {
        let ns = view.string as NSString
        let needleRange = ns.range(of: needle)
        try #require(needleRange.location != NSNotFound, "未找到行: \(needle)")
        let lineRange = ns.lineRange(for: NSRange(location: needleRange.location, length: 0))
        let bodyRange = ns.range(of: firstBodyToken, options: [], range: lineRange)
        try #require(bodyRange.location != NSNotFound, "未找到正文起始词: \(firstBodyToken)")

        let manager = try #require(view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        manager.ensureLayout(for: content.documentRange)
        let loc = try #require(content.location(content.documentRange.location, offsetBy: lineRange.location))
        let fragment = try #require(manager.textLayoutFragment(for: loc))
        let lines = fragment.textLineFragments
        try #require(lines.count >= 2, "测试样本需折成至少 2 行: \(needle)")

        let localBodyOffset = bodyRange.location - lineRange.location
        // TextKit 2 将段落公共左缩进（如 baseListIndent）计入 layoutFragmentFrame.minX，line.typographicBounds 为片段局部坐标。
        let fragmentMinX = fragment.layoutFragmentFrame.minX
        let firstLineStartX = fragmentMinX + lines[0].typographicBounds.minX
        let firstLineBodyX = firstLineStartX + lines[0].locationForCharacter(at: localBodyOffset).x
        let secondLineStartX = fragmentMinX + lines[1].typographicBounds.minX + lines[1].locationForCharacter(at: lines[1].characterRange.location).x
        let expectedBaseIndent = MacTypography.baseListIndent(fontSize: view.bodyFontSize)
        #expect(firstLineStartX >= expectedBaseIndent - 0.5,
                "列表项应具整体块级左缩进(\(needle)): firstLineStartX=\(firstLineStartX), expected>=\(expectedBaseIndent)")
        #expect(firstLineBodyX > expectedBaseIndent + 4, "列表前缀应具有正宽度: \(needle)")
        #expect(abs(secondLineStartX - firstLineBodyX) <= 1.5,
                "折行悬挂缩进未对齐(\(needle)): firstBodyX=\(firstLineBodyX), secondLineX=\(secondLineStartX)")
    }

    @Test func listHangingIndentAlignsWrappedLinesInReadingAndEditingModes() async throws {
        let tail = String(repeating: "用于验证折行后第二行文字起点与第一行正文首字精准平齐的长文本示例内容。", count: 3)
        let source = """
        # 列表悬挂缩进测试

        - 无序首字 \(tail)
        * 星号首字 \(tail)
        + 加号首字 \(tail)
        1. 有序一首字 \(tail)
        10. 有序十首字 \(tail)
        2) 括号首字 \(tail)
        - [ ] 待办首字 \(tail)
        - [x] 已完成首字 \(tail)
          - 二级缩进首字 \(tail)
            1. 三级有序首字 \(tail)
        > - 引用列表首字 \(tail)

        尾行停靠点
        """

        // 1. 阅读态验证
        let reading = try ReadingTests.Fixture(source)
        reading.editing.window.setContentSize(NSSize(width: 480, height: 640))
        reading.editing.scroll.frame = NSRect(x: 0, y: 0, width: 480, height: 640)
        try await reading.start()
        reading.editing.layoutHost()

        for (needle, token) in [
            ("无序首字", "无序首字"),
            ("星号首字", "星号首字"),
            ("加号首字", "加号首字"),
            ("有序一首字", "有序一首字"),
            ("有序十首字", "有序十首字"),
            ("括号首字", "括号首字"),
            ("待办首字", "待办首字"),
            ("已完成首字", "已完成首字"),
            ("二级缩进首字", "二级缩进首字"),
            ("三级有序首字", "三级有序首字"),
            ("引用列表首字", "引用列表首字"),
        ] {
            try verifyHangingIndent(in: reading.view, lineContaining: needle, firstBodyToken: token)
        }
        await reading.close()

        // 2. 编辑态验证：非活动行（实时预览投影态）与活动行（原始 Markdown 标记态）
        let editing = try EditingTests.Fixture(source)
        editing.window.setContentSize(NSSize(width: 480, height: 640))
        editing.scroll.frame = NSRect(x: 0, y: 0, width: 480, height: 640)
        try await editing.ready()
        for _ in 0..<400 where editing.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        editing.layoutHost()

        let ns = source as NSString
        let tailLoc = ns.range(of: "尾行停靠点").location
        editing.view.setSelectedRange(NSRange(location: tailLoc, length: 0))
        editing.layoutHost()

        // 非活动行检查
        for (needle, token) in [
            ("- 无序首字", "无序首字"),
            ("1. 有序一首字", "有序一首字"),
            ("10. 有序十首字", "有序十首字"),
            ("2) 括号首字", "括号首字"),
            ("- [ ] 待办首字", "待办首字"),
            ("- [x] 已完成首字", "已完成首字"),
            ("  - 二级缩进首字", "二级缩进首字"),
            ("    1. 三级有序首字", "三级有序首字"),
            ("> - 引用列表首字", "引用列表首字"),
        ] {
            try verifyHangingIndent(in: editing.view, lineContaining: needle, firstBodyToken: token)
        }

        // 比较非活动任务行（`☐ `）与活动任务行（`- [ ] `）的 headIndent：非活动行不应计入 `\u{2060}` 隐藏字符宽度。
        let taskLine = ns.lineRange(for: ns.range(of: "- [ ] 待办首字"))
        let storage = try #require(editing.view.diagramStorage)
        let inactiveTaskPara = try #require(storage.textContentStorage(storage, textParagraphWith: taskLine)).attributedString
        let inactiveIndent = (inactiveTaskPara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)?.headIndent ?? 0

        // 光标切入各列表项，验证活动行按当前显示源码前缀对齐。
        for (needle, token) in [
            ("- 无序首字", "无序首字"),
            ("- [ ] 待办首字", "待办首字"),
            ("10. 有序十首字", "有序十首字"),
            ("  - 二级缩进首字", "二级缩进首字"),
        ] {
            let loc = ns.range(of: needle).location
            editing.view.setSelectedRange(NSRange(location: loc, length: 0))
            editing.layoutHost()
            try verifyHangingIndent(in: editing.view, lineContaining: needle, firstBodyToken: token)
        }

        editing.view.setSelectedRange(NSRange(location: taskLine.location, length: 0))
        editing.layoutHost()
        let activeTaskPara = try #require(storage.textContentStorage(storage, textParagraphWith: taskLine)).attributedString
        let activeIndent = (activeTaskPara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)?.headIndent ?? 0
        #expect(activeIndent > inactiveIndent + 4)

        // 窄窗保护：极深缩进的 headIndent 不超过可用宽度的 45%。
        let deepSource = String(repeating: " ", count: 60) + "- 极深缩进列表项 " + tail + "\n"
        let narrow = try EditingTests.Fixture(deepSource)
        narrow.window.setContentSize(NSSize(width: 320, height: 400))
        narrow.scroll.frame = NSRect(x: 0, y: 0, width: 320, height: 400)
        try await narrow.ready()
        for _ in 0..<400 where narrow.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        narrow.layoutHost()
        let deepStorage = try #require(narrow.view.diagramStorage)
        let deepPara = try #require(deepStorage.textContentStorage(deepStorage, textParagraphWith: NSRange(location: 0, length: (deepSource as NSString).length))).attributedString
        let clampedIndent = (deepPara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)?.headIndent ?? 0
        #expect(clampedIndent <= narrow.view.layoutContentWidth * 0.45 + 0.5)
        await narrow.close()
        await editing.close()
    }

    @Test func typographySpacingScalesWithFontSizeAndCoordinatesReadingVsEditing() {
        // 15 pt 基线（Newsprint 排版结构升级）
        #expect(MacTypography.headingScale(level: 1) == 1.80)
        #expect(MacTypography.headingScale(level: 2) == 1.35)
        #expect(MacTypography.headingScale(level: 3) == 1.18)
        #expect(MacTypography.bodyLineSpacing(fontSize: 15) == 7)
        #expect(MacTypography.codeBlockLineSpacing(fontSize: 15) == 5)
        #expect(MacTypography.headingSpacing(level: 1, fontSize: 15) == (24, 18))
        #expect(MacTypography.headingSpacing(level: 2, fontSize: 15) == (30, 10))
        #expect(MacTypography.headingSpacing(level: 3, fontSize: 15) == (24, 8))
        #expect(MacTypography.headingSpacing(level: 4, fontSize: 15) == (18, 6))
        #expect(MacTypography.baseListIndent(fontSize: 15) == 17)
        #expect(MacTypography.listIndentStep(fontSize: 15) == 22)
        #expect(MacTypography.quoteIndent(fontSize: 15) == 16)
        #expect(MacTypography.unorderedBullet(forDepth: 0) == 0x2022)
        #expect(MacTypography.unorderedBullet(forDepth: 1) == 0x25E6)
        #expect(MacTypography.unorderedBullet(forDepth: 2) == 0x25AA)
        #expect(MacTypography.unorderedBullet(forDepth: 3) == 0x2022)

        // 12 pt / 20 pt 自适应缩放
        #expect(MacTypography.bodyLineSpacing(fontSize: 12) == 6)
        #expect(MacTypography.bodyLineSpacing(fontSize: 20) == 9)
        #expect(MacTypography.codeBlockLineSpacing(fontSize: 12) == 4)
        #expect(MacTypography.codeBlockLineSpacing(fontSize: 20) == 6)
        #expect(MacTypography.baseListIndent(fontSize: 12) == 14)
        #expect(MacTypography.baseListIndent(fontSize: 20) == 23)
        #expect(MacTypography.listIndentStep(fontSize: 12) == 17)
        #expect(MacTypography.listIndentStep(fontSize: 20) == 29)

        // 阅读态 vs 编辑态段距协调，行内代码保持正文行距
        let readingBody = MacTypography.paragraphStyle(for: 0, fontSize: 15)
        let editingBody = MacTypography.paragraphStyle(for: 0, fontSize: 15)
        let inlineCode = MacTypography.paragraphStyle(for: 16, fontSize: 15)
        let codeBlock = MacTypography.paragraphStyle(for: 32, fontSize: 15)
        #expect(readingBody.lineSpacing == 7)
        #expect(readingBody.paragraphSpacing == 4)
        #expect(MacTypography.listParagraphSpacing(fontSize: 15) == 5)
        #expect(editingBody.lineSpacing == 7)
        #expect(editingBody.paragraphSpacing == readingBody.paragraphSpacing)
        #expect(inlineCode.lineSpacing == 7)
        #expect(codeBlock.lineSpacing == 5)
        #expect(codeBlock.paragraphSpacing == 0)
    }

    // MARK: - M13b A1：双向切换精确视口偏移保锚与异步图表/表格安装零跳动补偿

    @Test func readEditRoundTripPreservesViewportOffsetAcrossPrecedingDiagramsAndTables() async throws {
        let source = Self.longRichDocument
        let reading = try ReadingTests.Fixture(source)
        reading.view.minimumDocumentHeightForTesting = 0
        try await reading.start(mathService: MathTests.service())
        let ns = source as NSString

        // 目标位于前置表格、公式与 Mermaid 图块之后的下半段正文。
        let targetNeedle = "下半段第 45 段"
        let targetSourceRange = ns.range(of: targetNeedle)
        try #require(targetSourceRange.location != NSNotFound)

        // 将阅读视口滚动至使目标行距离视口顶部约 120 pt。
        let desiredOffset: CGFloat = 120
        let targetDisplayPos = reading.coordinator.displayPosition(source: targetSourceRange.location)
        let targetDisplayRect = try #require(reading.view.characterLineRect(at: targetDisplayPos, ensureLayout: true))
        let readingScroll = reading.editing.scroll
        readingScroll.contentView.scroll(to: CGPoint(x: 0, y: max(0, targetDisplayRect.minY - desiredOffset)))
        readingScroll.reflectScrolledClipView(readingScroll.contentView)
        reading.editing.layoutHost()

        let readingOffsetBefore = try #require(reading.view.viewportOffsetForCharacter(at: targetDisplayPos))
        #expect(abs(readingOffsetBefore - desiredOffset) <= 2.0)

        // 模拟阅读→编辑切换：携带 sourceAnchor 与 sourceAnchorViewportOffset。
        reading.document.sourceAnchor = targetSourceRange.location
        reading.document.sourceSelectionLength = 0
        reading.document.sourceAnchorViewportOffset = readingOffsetBefore
        reading.coordinator.detach()

        let editWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 820, height: 560),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        editWindow.isReleasedWhenClosed = false
        defer { editWindow.close() }
        let (_, editView, editCoord) = try await makeEditingSurfaceAndAttach(
            document: reading.document,
            path: reading.editing.path,
            vault: reading.editing.vault.path,
            service: reading.editing.service,
            core: reading.editing.core,
            window: editWindow,
            attachAfterReload: true
        )

        // 前置图表与表格均已异步安装完成，且偏移已消费清空。
        #expect(reading.document.sourceAnchorViewportOffset == nil)
        #expect(!editCoord.hasPendingInitialAnchor)
        #expect(editView.blocks.contains { $0.prepared != nil })
        #expect(!editView.mediaViews.isEmpty)

        // 目标行稳稳停在原相对视口位置（~120 pt）附近，不再跳回顶端或强制贴顶。
        let editTargetRect = try #require(editView.characterLineRect(at: targetSourceRange.location, ensureLayout: true))
        let editOffsetAfter = editTargetRect.minY - editView.visibleRect.minY
        #expect(abs(editOffsetAfter - readingOffsetBefore) <= 4.0,
                "切入编辑后相对视口偏移偏差过大: before=\(readingOffsetBefore), after=\(editOffsetAfter)")

        // 反向编辑→阅读切回：记录编辑态当前锚点行的相对视口偏移，挂载全新阅读表面验证按相同相对位置平稳对齐。
        let editOffsetForReturn = try #require(editView.viewportOffsetForCharacter(at: targetSourceRange.location))
        #expect(abs(editOffsetForReturn - readingOffsetBefore) <= 4.0)
        reading.document.sourceAnchor = targetSourceRange.location
        reading.document.sourceSelectionLength = 0
        reading.document.sourceAnchorViewportOffset = editOffsetForReturn
        editCoord.detach()

        let returnWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 820, height: 560),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        returnWindow.isReleasedWhenClosed = false
        defer { returnWindow.close() }
        let returnScroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: 820, height: 560))
        returnScroll.hasVerticalScroller = true
        returnScroll.autohidesScrollers = true
        let returnView = DiagramTextView(diagramLayout: true)
        returnView.isReading = true
        returnView.isEditable = false
        returnView.isSelectable = true
        returnView.isRichText = true
        returnView.allowsUndo = false
        returnView.isVerticallyResizable = true
        returnView.isHorizontallyResizable = false
        returnView.textContainerInset = NSSize(width: 30, height: 24)
        returnView.textContainer?.lineFragmentPadding = 0
        returnView.textContainer?.widthTracksTextView = true
        returnView.autoresizingMask = [.width]
        returnScroll.documentView = returnView
        let returnCoord = ReadingText.Coordinator()
        returnCoord.view = returnView
        returnView.readingCoordinator = returnCoord
        returnWindow.contentView = returnScroll
        returnWindow.makeKeyAndOrderFront(nil)
        returnWindow.layoutIfNeeded()
        returnCoord.update(ReadingText(
            mathService: MathTests.service(),
            document: reading.document,
            path: reading.editing.path,
            vault: reading.editing.vault.path,
            fontSize: 15,
            service: reading.editing.service,
            core: reading.editing.core,
            openSource: { _, _ in },
            remember: { _, _ in }
        ))
        for _ in 0..<600 {
            returnWindow.contentView?.layoutSubtreeIfNeeded()
            returnScroll.layoutSubtreeIfNeeded()
            if !returnCoord.pending && !returnView.diagramPending
                && returnCoord.model?.revision == reading.document.revision {
                break
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        returnScroll.layoutSubtreeIfNeeded()
        #expect(!returnCoord.pending)
        #expect(reading.document.sourceAnchorViewportOffset == nil)
        let returnDisplayPos = returnCoord.displayPosition(source: targetSourceRange.location)
        let returnRect = try #require(returnView.characterLineRect(at: returnDisplayPos, ensureLayout: true))
        let returnOffsetAfter = returnRect.minY - returnView.visibleRect.minY
        #expect(abs(returnOffsetAfter - editOffsetForReturn) <= 4.0,
                "切回阅读后相对视口偏移偏差过大: before=\(editOffsetForReturn), after=\(returnOffsetAfter)")

        returnCoord.detach()
        await reading.close()
    }

    @Test func asyncDiagramAndTableInstallCompensatesViewportWithoutJump() async throws {
        let source = Self.longRichDocument
        let f = try EditingTests.Fixture(source)
        f.view.minimumDocumentHeightForTesting = 0
        try await f.ready()
        for _ in 0..<400 where f.coordinator.styling.pending || f.view.diagramPending {
            try await Task.sleep(for: .milliseconds(10))
        }
        f.layoutHost()

        // 卸载前文已装入的图表与媒体以模拟“前文尚未撑高”，手动滚动将目标行置于距离视口顶部 ~130 pt。
        let ns = source as NSString
        let targetRange = ns.range(of: "下半段第 45 段")
        try #require(targetRange.location != NSNotFound)
        f.view.setSelectedRange(NSRange(location: targetRange.location, length: 0))
        f.view.clearAttachedContent()
        f.layoutHost()

        let targetBefore = try #require(f.view.characterLineRect(at: targetRange.location, ensureLayout: true))
        let desiredOffset: CGFloat = 130
        f.scroll.contentView.scroll(to: CGPoint(x: 0, y: max(0, targetBefore.minY - desiredOffset)))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        f.layoutHost()
        f.coordinator.userDidInteract()
        #expect(!f.coordinator.hasPendingInitialAnchor)

        let offsetBeforeInstall = try #require(f.view.viewportOffsetForCharacter(at: targetRange.location))
        let scrollYBeforeInstall = f.scroll.contentView.bounds.origin.y
        #expect(abs(offsetBeforeInstall - desiredOffset) <= 2.0)

        // 触发异步 schedule() 安装前文 Mermaid 图与表格，验证视口同步按 deltaY 补偿，目标行稳钉原屏幕 Y。
        f.coordinator.schedule(force: true)
        for _ in 0..<500 where f.view.diagramPending || f.view.mediaViews.isEmpty {
            f.layoutHost()
            try await Task.sleep(for: .milliseconds(10))
        }
        f.layoutHost()
        #expect(f.view.blocks.contains { $0.prepared != nil })
        #expect(!f.view.mediaViews.isEmpty)

        let targetAfter = try #require(f.view.characterLineRect(at: targetRange.location, ensureLayout: true))
        let offsetAfterInstall = targetAfter.minY - f.view.visibleRect.minY
        #expect(abs(offsetAfterInstall - offsetBeforeInstall) <= 3.0,
                "前文图表/表格装入导致可视行跳动: before=\(offsetBeforeInstall), after=\(offsetAfterInstall), scrollBefore=\(scrollYBeforeInstall), scrollAfter=\(f.scroll.contentView.bounds.origin.y)")

        await f.close()
    }

    // MARK: - M13b A2：Newsprint 排版结构升级（H1 底线/首段段前距、引用左缩进与 3pt 竖条、列表块缩进、表格表头/斑马纹）

    @Test func newsprintHeadingsQuotesListsAndTableVisualStyles() async throws {
        let source = """
        # 文档主标题

        普通正文段落，用于检验块间阅读留白与默认系统无衬线字体的整体层次。

        ## 第二章 章节分隔

        ### 2.1 三级小节

        > 这是一段引用块文字，检验左缩进与 3 pt 左侧引用竖条。
        > - 引用块内部嵌套列表项，保持相对引用块的进一步缩进。

        > [!note] 提示卡片
        > 提示正文内容。

        - 普通无序列表项
        - [ ] 非活动任务复选框点击回归校验

        | 维度 | 指标 | 说明 |
        | --- | --- | --- |
        | 第一行 | 100 | 奇数数据行 |
        | 第二行 | 200 | 偶数数据行斑马纹 |
        | 第三行 | 300 | 奇数数据行 |
        | 第四行 | 400 | 偶数数据行斑马纹 |

        尾行光标停靠点
        """

        // 1. 编辑态检验：H1 27pt + 首段段前距归零 + 底线纳入绘制表面 + H2/H3 大段前距 + 引用缩进 + 列表块缩进 + 非活动复选框点击。
        let editing = try EditingTests.Fixture(source)
        try await editing.ready()
        for _ in 0..<400 where editing.coordinator.styling.pending || editing.view.diagramPending {
            try await Task.sleep(for: .milliseconds(10))
        }
        let ns = source as NSString
        editing.view.setSelectedRange(NSRange(location: ns.range(of: "尾行光标停靠点").location, length: 0))
        editing.layoutHost()

        let editStorage = try #require(editing.view.diagramStorage)
        let h1Line = ns.lineRange(for: ns.range(of: "# 文档主标题"))
        let h1Para = try #require(editStorage.textContentStorage(editStorage, textParagraphWith: h1Line)).attributedString
        let h1Style = try #require(h1Para.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        let h1Font = try #require(h1Para.attribute(.font, at: 2, effectiveRange: nil) as? NSFont)
        #expect(h1Font.pointSize == 27)
        #expect(h1Style.paragraphSpacingBefore == 0)
        #expect(h1Style.paragraphSpacing == 18)

        let editManager = try #require(editing.view.textLayoutManager)
        let editContent = try #require(editManager.textContentManager)
        editManager.ensureLayout(for: editContent.documentRange)
        let h1Fragment = try #require(editManager.textLayoutFragment(for: editContent.documentRange.location) as? NoteLayoutFragment)
        #expect(h1Fragment.headingLevel == 1)
        #expect(h1Fragment.renderingSurfaceBounds.width >= h1Fragment.noticeWidth - 1)
        #expect(h1Fragment.renderingSurfaceBounds.maxY >= h1Fragment.h1RuleLocalY + NoteLayoutFragment.h1RuleHeight - 0.5)

        let h2Line = ns.lineRange(for: ns.range(of: "## 第二章"))
        let h2Para = try #require(editStorage.textContentStorage(editStorage, textParagraphWith: h2Line)).attributedString
        let h2Style = try #require(h2Para.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        let h2Font = try #require(h2Para.attribute(.font, at: 3, effectiveRange: nil) as? NSFont)
        #expect(abs(h2Font.pointSize - 20.25) < 0.01)
        #expect(h2Style.paragraphSpacingBefore == 30)
        #expect(h2Style.paragraphSpacing == 10)

        let h3Line = ns.lineRange(for: ns.range(of: "### 2.1"))
        let h3Para = try #require(editStorage.textContentStorage(editStorage, textParagraphWith: h3Line)).attributedString
        let h3Style = try #require(h3Para.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        let h3Font = try #require(h3Para.attribute(.font, at: 4, effectiveRange: nil) as? NSFont)
        #expect(abs(h3Font.pointSize - 17.7) < 0.01)
        #expect(h3Style.paragraphSpacingBefore == 24)
        #expect(h3Style.paragraphSpacing == 8)

        let quoteLine = ns.lineRange(for: ns.range(of: "> 这是一段引用块文字"))
        let quotePara = try #require(editStorage.textContentStorage(editStorage, textParagraphWith: quoteLine)).attributedString
        let quoteStyle = try #require(quotePara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        #expect(quoteStyle.firstLineHeadIndent == 16)
        #expect(quoteStyle.headIndent == 16)
        #expect(NoteLayoutFragment.quoteBarWidth == 3)
        let quoteLoc = try #require(editContent.location(editContent.documentRange.location, offsetBy: quoteLine.location))
        let quoteFragment = try #require(editManager.textLayoutFragment(for: quoteLoc) as? NoteLayoutFragment)
        #expect(quoteFragment.layoutFragmentFrame.minX >= 15.5)
        #expect(quoteFragment.renderingSurfaceBounds.minX <= -quoteFragment.layoutFragmentFrame.minX + 0.5)

        let quoteListLine = ns.lineRange(for: ns.range(of: "> - 引用块内部嵌套列表项"))
        let quoteListPara = try #require(editStorage.textContentStorage(editStorage, textParagraphWith: quoteListLine)).attributedString
        let quoteListStyle = try #require(quoteListPara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        #expect(quoteListStyle.firstLineHeadIndent == 33)
        #expect(quoteListStyle.headIndent > quoteListStyle.firstLineHeadIndent)

        let listLine = ns.lineRange(for: ns.range(of: "- 普通无序列表项"))
        let listPara = try #require(editStorage.textContentStorage(editStorage, textParagraphWith: listLine)).attributedString
        let listStyle = try #require(listPara.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        #expect(listStyle.firstLineHeadIndent == 17)
        #expect(listStyle.headIndent > 17)

        // 启用 firstLineHeadIndent 后，编辑态非活动行复选框点击仍精确命中并切换。
        let taskRange = ns.range(of: "- [ ] 非活动任务复选框点击回归校验")
        editing.view.scrollRangeToVisible(taskRange)
        editing.layoutHost()
        let boxRect = editing.view.firstRect(forCharacterRange: NSRange(location: taskRange.location, length: 1), actualRange: nil)
        try #require(!boxRect.isEmpty)
        let boxWindowPoint = editing.window.convertPoint(fromScreen: CGPoint(x: boxRect.midX, y: boxRect.midY))
        try sendClick(to: editing.view, in: editing.window, at: boxWindowPoint, timestamp: 0, eventNumber: 1)
        editing.layoutHost()
        #expect(editing.view.string.contains("- [x] 非活动任务复选框点击回归校验"))
        await editing.close()

        // 2. 阅读态检验：H1 首段段前距归零与底线、表格表头底色与偶数行斑马纹（亮/暗双主题像素验证）+ canReuse 校验。
        let reading = try ReadingTests.Fixture(source)
        try await reading.start()
        reading.editing.layoutHost()

        let readStorage = try #require(reading.view.diagramStorage)
        let readNS = reading.view.string as NSString
        let readH1Line = readNS.lineRange(for: NSRange(location: 0, length: 0))
        let readH1Para = try #require(readStorage.textContentStorage(readStorage, textParagraphWith: readH1Line)).attributedString
        let readH1Style = try #require(readH1Para.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
        #expect(readH1Style.paragraphSpacingBefore == 0)
        #expect(readH1Style.paragraphSpacing == 18)

        let tableMedia = try #require(reading.view.mediaViews.first { $0.tableCanvasView != nil })
        let tableCanvas = try #require(tableMedia.tableCanvasView)
        #expect(tableMedia.canReuse(for: tableMedia.prepared, width: tableMedia.renderWidth, size: tableMedia.renderSize,
                                    vault: tableMedia.vault, knowledgeVersion: tableMedia.knowledgeVersion,
                                    dark: tableMedia.renderDark, increasedContrast: tableMedia.renderIncreasedContrast,
                                    scrollerStyle: tableMedia.renderScrollerStyle))
        #expect(!tableMedia.canReuse(for: tableMedia.prepared, width: tableMedia.renderWidth, size: tableMedia.renderSize,
                                     vault: tableMedia.vault, knowledgeVersion: tableMedia.knowledgeVersion,
                                     dark: !tableMedia.renderDark, increasedContrast: tableMedia.renderIncreasedContrast,
                                     scrollerStyle: tableMedia.renderScrollerStyle))
        #expect(!tableMedia.canReuse(for: tableMedia.prepared, width: tableMedia.renderWidth, size: tableMedia.renderSize,
                                     vault: tableMedia.vault, knowledgeVersion: tableMedia.knowledgeVersion,
                                     dark: tableMedia.renderDark, increasedContrast: !tableMedia.renderIncreasedContrast,
                                     scrollerStyle: tableMedia.renderScrollerStyle))

        // 在浅色与深色两种外观下离屏绘制 TableCanvas，取各行右侧空白背景像素验证表头底色与偶数行斑马纹。
        func renderTableRowLuminance(appearanceName: NSAppearance.Name, background: NSColor) throws -> [CGFloat] {
            let appearance = try #require(NSAppearance(named: appearanceName))
            tableCanvas.appearance = appearance
            let width = max(1, Int(ceil(tableCanvas.bounds.width)))
            let height = max(1, Int(ceil(tableCanvas.bounds.height)))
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
            let flippedCtx = NSGraphicsContext(cgContext: cg, flipped: true)
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = flippedCtx
            appearance.performAsCurrentDrawingAppearance {
                background.setFill()
                NSRect(x: 0, y: 0, width: width, height: height).fill()
                tableCanvas.draw(tableCanvas.bounds)
            }
            flippedCtx.flushGraphics()
            NSGraphicsContext.restoreGraphicsState()
            cg.restoreGState()

            let rowHeight = CGFloat(height) / 5.0
            let sampleX = max(2, width - 3)
            return (0..<5).map { row in
                // NSBitmapImageRep 坐标系 y=0 在顶部，直接与 flipped TableCanvas 一致。
                let sampleY = min(height - 2, max(2, Int(floor((CGFloat(row) + 0.5) * rowHeight))))
                let color = rep.colorAt(x: sampleX, y: sampleY)?.usingColorSpace(.deviceRGB) ?? .black
                return 0.299 * color.redComponent + 0.587 * color.greenComponent + 0.114 * color.blueComponent
            }
        }

        let lightLuma = try renderTableRowLuminance(appearanceName: .aqua, background: .white)
        // 浅色底（白底）：表头比奇数行更暗，偶数行（row 2, 4）比奇数行（row 1, 3）略暗且浅于表头。
        #expect(lightLuma[0] < lightLuma[1] - 0.02, "浅色表头底色未生效: \(lightLuma)")
        #expect(lightLuma[2] < lightLuma[1] - 0.01, "浅色偶数行斑马纹未生效: \(lightLuma)")
        #expect(lightLuma[4] < lightLuma[3] - 0.01, "浅色偶数行斑马纹未生效: \(lightLuma)")
        #expect(lightLuma[0] < lightLuma[2] - 0.01, "浅色表头应深于偶数斑马纹: \(lightLuma)")

        let darkLuma = try renderTableRowLuminance(appearanceName: .darkAqua, background: NSColor(white: 0.12, alpha: 1))
        // 深色底（深灰底）：表头比奇数行更亮，偶数行（row 2, 4）比奇数行（row 1, 3）略亮且低于表头。
        #expect(darkLuma[0] > darkLuma[1] + 0.02, "深色表头底色未生效: \(darkLuma)")
        #expect(darkLuma[2] > darkLuma[1] + 0.01, "深色偶数行斑马纹未生效: \(darkLuma)")
        #expect(darkLuma[4] > darkLuma[3] + 0.01, "深色偶数行斑马纹未生效: \(darkLuma)")
        #expect(darkLuma[0] > darkLuma[2] + 0.01, "深色表头应亮于偶数斑马纹: \(darkLuma)")

        await reading.close()
    }

    // MARK: - A3：Mermaid 专注模式全屏画布与悬浮玻璃可隐藏顶栏

    private func makeFocusHost() async throws -> (EditingTests.Fixture, NSWindow, FocusModeView) {
        let source = "flowchart TB\nA[入口] --> B[处理节点]\nB --> C[结果]\nB --> D[分支]\n"
        let editing = try EditingTests.Fixture(source, path: "focus.mmd")
        let session = DiagramFocusSession(
            note: editing.path,
            vault: editing.vault.path,
            ordinal: 1,
            document: editing.document,
            reading: false,
            selection: NSRange(location: 0, length: 0),
            scroll: .zero,
            initial: nil
        )
        let focus = FocusModeView(
            session: session,
            core: editing.core,
            fontSize: 15,
            onExit: {},
            onJump: { _ in },
            onCollapse: { _ in },
            onPersist: { _, _, _ in }
        )
        focus.autoHideDelay = .milliseconds(80)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 700),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        let container = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 700))
        window.contentView = container
        container.addSubview(focus)
        focus.frame = container.bounds
        focus.autoresizingMask = [.width, .height]
        window.makeKeyAndOrderFront(nil)
        window.makeKey()
        focus.layoutSubtreeIfNeeded()
        for _ in 0..<500 where !focus.canvas.inspectionReady {
            focus.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(focus.canvas.inspectionReady)
        return (editing, window, focus)
    }

    @Test func focusModeCanvasFillsBoundsAndFloatingBarAutoHidesWithHitTestPassThrough() async throws {
        let (editing, window, focus) = try await makeFocusHost()
        defer { window.close() }

        // 1. 画布全屏铺满，悬浮控制条为居中玻璃胶囊（非全宽黑条）。
        #expect(focus.canvas.frame == focus.bounds)
        #expect(focus.inspectionBarVisualEffectView.material == .popover)
        #expect(focus.inspectionBarFrame.width < focus.bounds.width - 100)
        #expect(focus.inspectionBarFrame.minY >= focus.inspectionTopInset)
        #expect(!(focus.inspectionPinButton.accessibilityLabel() ?? "").isEmpty)
        #expect(!(focus.inspectionHideButton.accessibilityLabel() ?? "").isEmpty)

        // 2. 鼠标移出顶部热区后自动淡出隐藏，且隐藏态 hitTest 透传底层画布。
        let barCenter = CGPoint(x: focus.inspectionBarFrame.midX, y: focus.inspectionBarFrame.midY)
        focus.inspectionMovePointer(to: CGPoint(x: 450, y: 420))
        for _ in 0..<100 where focus.inspectionBarVisible {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(!focus.inspectionBarVisible)
        let hitWhenHidden = focus.hitTest(barCenter)
        #expect(hitWhenHidden === focus.canvas)

        // 3. 鼠标移回顶部热区自动呼出。
        focus.inspectionMovePointer(to: CGPoint(x: 450, y: focus.inspectionTopInset + 10))
        #expect(focus.inspectionBarVisible)

        // 4. 节点搜索激活期间禁止自动隐藏；关闭搜索后恢复自动隐藏。
        let searchKey = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: "f",
            charactersIgnoringModifiers: "f", isARepeat: false, keyCode: 3
        ))
        window.makeFirstResponder(focus.canvas)
        #expect(focus.performKeyEquivalent(with: searchKey))
        #expect(focus.inspectionSearchVisible)
        focus.inspectionMovePointer(to: CGPoint(x: 450, y: 420))
        try await Task.sleep(for: .milliseconds(250))
        #expect(focus.inspectionBarVisible)

        focus.inspectionCloseSearch()
        for _ in 0..<100 where focus.inspectionBarVisible {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(!focus.inspectionBarVisible)

        // 5. 固定按钮阻止自动隐藏；手动隐藏按钮立即收起；⌥⌘T 呼出。
        focus.inspectionMovePointer(to: CGPoint(x: 450, y: focus.inspectionTopInset + 10))
        #expect(focus.inspectionBarVisible)
        focus.inspectionTogglePin()
        #expect(focus.inspectionBarPinned)
        focus.inspectionMovePointer(to: CGPoint(x: 450, y: 420))
        try await Task.sleep(for: .milliseconds(250))
        #expect(focus.inspectionBarVisible)

        focus.inspectionHideBar()
        for _ in 0..<100 where focus.inspectionBarVisible {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(!focus.inspectionBarVisible)
        #expect(!focus.inspectionBarPinned)

        let toggleKey = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command, .option], timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: "t",
            charactersIgnoringModifiers: "t", isARepeat: false, keyCode: 17
        ))
        #expect(FocusKeyCommand.resolve(toggleKey) == .toggleBar)
        window.makeFirstResponder(focus.canvas)
        #expect(focus.performKeyEquivalent(with: toggleKey))
        #expect(focus.inspectionBarVisible)

        await editing.close()
    }

    // MARK: - M13b v2 A2-list：多级嵌套列表层级缩进台阶、符号循环、折行悬挂对齐、任务点击与父级缩进联动

    private func markerStartX(in view: DiagramTextView, lineContaining needle: String, markerToken: String? = nil) throws -> (x: CGFloat, text: String, length: Int, lineLength: Int) {
        let ns = view.string as NSString
        let found = ns.range(of: needle)
        try #require(found.location != NSNotFound, "未找到目标行: \(needle)")
        let lineRange = ns.lineRange(for: NSRange(location: found.location, length: 0))
        let storage = try #require(view.diagramStorage)
        let paragraph = try #require(storage.textContentStorage(storage, textParagraphWith: lineRange))
        let rendered = paragraph.attributedString
        let renderedNS = rendered.string as NSString

        let localMarkerOffset: Int
        if let markerToken {
            let tokenRange = renderedNS.range(of: markerToken)
            try #require(tokenRange.location != NSNotFound, "显示段落未包含标记 \(markerToken): \(rendered.string)")
            localMarkerOffset = tokenRange.location
        } else {
            var idx = 0
            while idx < renderedNS.length {
                let u = renderedNS.character(at: idx)
                if u == 0x20 || u == 0x09 || u == 0x2060 {
                    idx += 1
                } else {
                    break
                }
            }
            localMarkerOffset = idx
        }

        let manager = try #require(view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        manager.ensureLayout(for: content.documentRange)
        let loc = try #require(content.location(content.documentRange.location, offsetBy: lineRange.location))
        let fragment = try #require(manager.textLayoutFragment(for: loc))
        let firstLine = try #require(fragment.textLineFragments.first)
        let x = fragment.layoutFragmentFrame.minX + firstLine.typographicBounds.minX + firstLine.locationForCharacter(at: localMarkerOffset).x
        let visible = rendered.string.replacingOccurrences(of: "\u{2060}", with: "").trimmingCharacters(in: .newlines)
        return (x, visible, rendered.length, lineRange.length)
    }

    @Test func listNestingDepthCoversTwoSpaceFourSpaceTabLooseAndQuotedBlocks() throws {
        func depth(_ text: String, containing needle: String, isReading: Bool) throws -> Int {
            let ns = text as NSString
            let found = ns.range(of: needle)
            try #require(found.location != NSNotFound)
            let line = ns.lineRange(for: NSRange(location: found.location, length: 0))
            return MacTypography.listNestingDepth(in: ns, range: line, isReading: isReading)
        }

        let twoSpaces = "- L1\n  - L2\n    - L3\n      - L4\n  - L2b\n"
        #expect(try depth(twoSpaces, containing: "L1", isReading: false) == 0)
        #expect(try depth(twoSpaces, containing: "L2\n", isReading: false) == 1)
        #expect(try depth(twoSpaces, containing: "L3", isReading: false) == 2)
        #expect(try depth(twoSpaces, containing: "L4", isReading: false) == 3)
        #expect(try depth(twoSpaces, containing: "L2b", isReading: false) == 1)

        let fourSpaces = "- L1\n    - L2\n        - L3\n            - L4\n"
        #expect(try depth(fourSpaces, containing: "L1", isReading: false) == 0)
        #expect(try depth(fourSpaces, containing: "L2", isReading: false) == 1)
        #expect(try depth(fourSpaces, containing: "L3", isReading: false) == 2)
        #expect(try depth(fourSpaces, containing: "L4", isReading: false) == 3)

        let tabs = "- L1\n\t- L2\n\t\t- L3\n\t\t\t- L4\n"
        #expect(try depth(tabs, containing: "L1", isReading: false) == 0)
        #expect(try depth(tabs, containing: "L2", isReading: false) == 1)
        #expect(try depth(tabs, containing: "L3", isReading: false) == 2)
        #expect(try depth(tabs, containing: "L4", isReading: false) == 3)

        let readingCompressed = "• L1\n  • L2\n      • L3\n          • L4\n"
        #expect(try depth(readingCompressed, containing: "L1", isReading: true) == 0)
        #expect(try depth(readingCompressed, containing: "L2", isReading: true) == 1)
        #expect(try depth(readingCompressed, containing: "L3", isReading: true) == 2)
        #expect(try depth(readingCompressed, containing: "L4", isReading: true) == 3)

        // 松散列表跳过单空行，连续两个空行重置块，引用深度变化自动断开，首项缩进 >= 2 自动压入隐式根 0。
        let looseAndReset = "- A\n\n  - A1\n\n    - A2\n\n\n    - Standalone\n> - Q1\n>   - Q2\n"
        #expect(try depth(looseAndReset, containing: "A1", isReading: false) == 1)
        #expect(try depth(looseAndReset, containing: "A2", isReading: false) == 2)
        #expect(try depth(looseAndReset, containing: "Standalone", isReading: false) == 1)
        #expect(try depth(looseAndReset, containing: "Q1", isReading: false) == 0)
        #expect(try depth(looseAndReset, containing: "Q2", isReading: false) == 1)
    }

    @Test func nestedListsShowClearStepIndentCyclicBulletsAndZeroActiveJumpAcrossIndentStyles() async throws {
        let wrapTail = String(repeating: "用于验证嵌套多级列表在窄宽折行时仍精准悬挂对齐正文首字的示例长句。", count: 3)
        let source = """
        # 多级嵌套列表区分度验证

        - 二空一级 \(wrapTail)
          - 二空二级 \(wrapTail)
            - 二空三级 \(wrapTail)
              - 二空四级 \(wrapTail)

        普通段落分隔

        - 四空一级
            - 四空二级
                - 四空三级
                    - 四空四级

        另一段落分隔

        - 制表一级
        \t- 制表二级
        \t\t- 制表三级
        \t\t\t- 制表四级

        > - 引用一级
        >   - 引用二级
        >     - 引用三级

        - 混合一级
          - [ ] 混合任务二级
            1. 混合有序三级 \(wrapTail)
              - 混合无序四级

        尾行停靠点
        """

        let expectedStep = MacTypography.listIndentStep(fontSize: 15)
        let expectedBullets = ["•", "◦", "▪", "•"]
        let groups: [(name: String, needles: [String])] = [
            ("2空格", ["二空一级", "二空二级", "二空三级", "二空四级"]),
            ("4空格", ["四空一级", "四空二级", "四空三级", "四空四级"]),
            ("Tab", ["制表一级", "制表二级", "制表三级", "制表四级"]),
        ]

        // 1. 阅读态：验证 2 空格 / 4 空格 / Tab 三种写法均具备 ~22 pt 台阶缩进、•→◦→▪→• 符号循环、等长与折行悬挂对齐。
        let reading = try ReadingTests.Fixture(source)
        reading.editing.window.setContentSize(NSSize(width: 520, height: 720))
        reading.editing.scroll.frame = NSRect(x: 0, y: 0, width: 520, height: 720)
        try await reading.start()
        reading.editing.layoutHost()

        for group in groups {
            var xs: [CGFloat] = []
            for (depth, needle) in group.needles.enumerated() {
                let info = try markerStartX(in: reading.view, lineContaining: needle)
                #expect(info.length == info.lineLength, "阅读态必须保持 UTF-16 等长(\(needle))")
                let trimmed = info.text.trimmingCharacters(in: .whitespaces)
                #expect(trimmed.hasPrefix(expectedBullets[depth]),
                        "阅读态(\(group.name) depth=\(depth)) 符号应为 \(expectedBullets[depth])，实得: \(trimmed)")
                xs.append(info.x)
            }
            for i in 1..<xs.count {
                let delta = xs[i] - xs[i - 1]
                #expect(abs(delta - expectedStep) <= 2.0,
                        "阅读态(\(group.name)) 第 \(i)->\(i + 1) 级缩进步距应约 \(expectedStep) pt，实得 \(delta) pt (xs=\(xs))")
            }
        }
        // 阅读态折行悬挂对齐（1–4 级 + 混合有序三级）
        for needle in ["二空一级", "二空二级", "二空三级", "二空四级", "混合有序三级"] {
            try verifyHangingIndent(in: reading.view, lineContaining: needle, firstBodyToken: needle)
        }
        // 引用内嵌套列表符号与缩进台阶
        let readQ1 = try markerStartX(in: reading.view, lineContaining: "引用一级")
        let readQ2 = try markerStartX(in: reading.view, lineContaining: "引用二级")
        let readQ3 = try markerStartX(in: reading.view, lineContaining: "引用三级")
        #expect(readQ1.text.trimmingCharacters(in: .whitespaces).hasPrefix("•"))
        #expect(readQ2.text.trimmingCharacters(in: .whitespaces).hasPrefix("◦"))
        #expect(readQ3.text.trimmingCharacters(in: .whitespaces).hasPrefix("▪"))
        #expect(abs((readQ2.x - readQ1.x) - expectedStep) <= 2.0)
        #expect(abs((readQ3.x - readQ2.x) - expectedStep) <= 2.0)
        await reading.close()

        // 2. 编辑态：非活动行 + 活动行标记 X 零横跳、符号循环、UTF-16 等长、折行悬挂对齐、⌘C 纯源码。
        let editing = try EditingTests.Fixture(source)
        editing.window.setContentSize(NSSize(width: 520, height: 720))
        editing.scroll.frame = NSRect(x: 0, y: 0, width: 520, height: 720)
        try await editing.ready()
        for _ in 0..<400 where editing.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        let ns = source as NSString
        let tailLoc = ns.range(of: "尾行停靠点").location
        editing.view.setSelectedRange(NSRange(location: tailLoc, length: 0))
        editing.layoutHost()

        for group in groups {
            var inactiveXs: [CGFloat] = []
            for (depth, needle) in group.needles.enumerated() {
                let info = try markerStartX(in: editing.view, lineContaining: needle)
                #expect(info.length == info.lineLength, "编辑态非活动行必须保持 UTF-16 等长(\(needle))")
                let trimmed = info.text.trimmingCharacters(in: .whitespaces)
                #expect(trimmed.hasPrefix(expectedBullets[depth]),
                        "编辑态非活动行(\(group.name) depth=\(depth)) 符号应为 \(expectedBullets[depth])，实得: \(trimmed)")
                inactiveXs.append(info.x)
            }
            for i in 1..<inactiveXs.count {
                let delta = inactiveXs[i] - inactiveXs[i - 1]
                #expect(abs(delta - expectedStep) <= 2.0,
                        "编辑态非活动行(\(group.name)) 第 \(i)->\(i + 1) 级步距应约 \(expectedStep) pt，实得 \(delta) pt (xs=\(inactiveXs))")
            }

            // 逐行切换为活动行，验证 `- ` 与 `•`/`◦`/`▪` 停在相同 X 坐标（偏差 <= 2 pt）。
            for (depth, needle) in group.needles.enumerated() {
                let loc = ns.range(of: needle).location
                editing.view.setSelectedRange(NSRange(location: loc, length: 0))
                editing.layoutHost()
                let active = try markerStartX(in: editing.view, lineContaining: needle, markerToken: "-")
                #expect(active.length == active.lineLength)
                #expect(abs(active.x - inactiveXs[depth]) <= 2.0,
                        "活动/非活动行切换标记 X 跳动过大(\(group.name) depth=\(depth)): inactive=\(inactiveXs[depth]), active=\(active.x)")
            }
            editing.view.setSelectedRange(NSRange(location: tailLoc, length: 0))
            editing.layoutHost()
        }

        // 编辑态非活动行折行悬挂对齐
        for needle in ["二空一级", "二空二级", "二空三级", "二空四级", "混合有序三级"] {
            try verifyHangingIndent(in: editing.view, lineContaining: needle, firstBodyToken: needle)
        }

        // ⌘C 复制多级嵌套列表区域，确保不含投影符号 `•`/`◦`/`▪`/`☐` 或 `\u{2060}`。
        let copyStart = ns.range(of: "- 二空一级").location
        let copyEnd = NSMaxRange(ns.range(of: "- 混合无序四级"))
        let copyRange = NSRange(location: copyStart, length: copyEnd - copyStart)
        editing.view.setSelectedRange(copyRange)
        editing.layoutHost()
        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        pasteboard.declareTypes(editing.view.writablePasteboardTypes, owner: nil)
        #expect(editing.view.writeSelection(to: pasteboard, types: editing.view.writablePasteboardTypes))
        let copied = try #require(pasteboard.string(forType: .string))
        #expect(copied == ns.substring(with: copyRange))
        #expect(!copied.contains("•"))
        #expect(!copied.contains("◦"))
        #expect(!copied.contains("▪"))
        #expect(!copied.contains("☐"))
        #expect(!copied.contains("\u{2060}"))

        await editing.close()
    }

    @Test func nestedTaskCheckboxesClickAndParentIndentRefreshImmediatelyWithoutUndoPollution() async throws {
        let source = """
        # 嵌套任务与父级缩进联动

        - 父项
          - 二级项
            - 三级项
              - 四级项
          - [ ] 二级任务
            - [x] 三级已完成任务

        尾行停靠点
        """

        let f = try EditingTests.Fixture(source)
        try await f.ready()
        for _ in 0..<400 where f.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        let ns = source as NSString
        let tailLoc = ns.range(of: "尾行停靠点").location
        f.view.setSelectedRange(NSRange(location: tailLoc, length: 0))
        f.layoutHost()

        // 1. 嵌套任务复选框点击（二级与三级）无回归，且不展开源码。
        for (clickIndex, (markerNeedle, expectedAfter)) in [
            ("- [ ] 二级任务", "  - [x] 二级任务"),
            ("- [x] 三级已完成任务", "    - [ ] 三级已完成任务"),
        ].enumerated() {
            let cur = f.view.string as NSString
            let taskLoc = cur.range(of: markerNeedle).location
            try #require(taskLoc != NSNotFound)
            f.view.scrollRangeToVisible(NSRange(location: taskLoc, length: 1))
            f.layoutHost()
            let boxRect = f.view.firstRect(forCharacterRange: NSRange(location: taskLoc, length: 1), actualRange: nil)
            try #require(!boxRect.isEmpty)
            let winPt = f.window.convertPoint(fromScreen: CGPoint(x: boxRect.midX, y: boxRect.midY))
            try sendClick(to: f.view, in: f.window, at: winPt, timestamp: Double(clickIndex) * 0.1, eventNumber: clickIndex + 1)
            for _ in 0..<200 where f.coordinator.styling.pending {
                try await Task.sleep(for: .milliseconds(5))
            }
            f.layoutHost()
            #expect(f.view.string.contains(expectedAfter))
        }
        // 撤销两次任务点击回到干净基线。
        f.view.undoManager?.undo()
        f.view.undoManager?.undo()
        for _ in 0..<200 where f.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        f.layoutHost()
        #expect(f.view.string == source)
        #expect(f.view.undoManager?.canUndo != true)

        // 2. 光标停在 `  - 二级项`，初始状态下非活动的 `三级项` 为 `▪`（depth 2）、`四级项` 为 `•`（depth 3）。
        let level2Range = (f.view.string as NSString).range(of: "二级项")
        f.view.setSelectedRange(NSRange(location: level2Range.location, length: 0))
        f.layoutHost()

        let level3Before = try markerStartX(in: f.view, lineContaining: "三级项")
        let level4Before = try markerStartX(in: f.view, lineContaining: "四级项")
        #expect(level3Before.text.trimmingCharacters(in: .whitespaces).hasPrefix("▪"))
        #expect(level4Before.text.trimmingCharacters(in: .whitespaces).hasPrefix("•"))

        // 3. 在 `  - 二级项` 上执行 Shift+Tab 减少缩进，不移动光标至子项，子项符号与缩进应立即刷新：
        //    `三级项` 变为 depth 1 (`◦`)、`四级项` 变为 depth 2 (`▪`)，且均左移约 1 级步距（22 pt）。
        f.view.undoManager?.groupsByEvent = false
        defer { f.view.undoManager?.groupsByEvent = true }
        f.view.undoManager?.beginUndoGrouping()
        f.view.insertBacktab(nil)
        f.view.undoManager?.endUndoGrouping()
        f.layoutHost()
        #expect(f.view.string.contains("\n- 二级项\n"))

        let level3AfterBacktab = try markerStartX(in: f.view, lineContaining: "三级项")
        let level4AfterBacktab = try markerStartX(in: f.view, lineContaining: "四级项")
        #expect(level3AfterBacktab.text.trimmingCharacters(in: .whitespaces).hasPrefix("◦"),
                "Shift+Tab 后三级项应即时刷新为 ◦，实得: \(level3AfterBacktab.text)")
        #expect(level4AfterBacktab.text.trimmingCharacters(in: .whitespaces).hasPrefix("▪"),
                "Shift+Tab 后四级项应即时刷新为 ▪，实得: \(level4AfterBacktab.text)")
        #expect(abs((level3Before.x - level3AfterBacktab.x) - MacTypography.listIndentStep(fontSize: 15)) <= 2.0)
        #expect(abs((level4Before.x - level4AfterBacktab.x) - MacTypography.listIndentStep(fontSize: 15)) <= 2.0)

        // 4. 在 `- 二级项` 上按 Tab 缩进为 `    - 二级项`（与 `    - 三级项` 同级），
        //    子项即时刷新：`三级项` 仍为 depth 1 (`◦`)、`四级项` 仍为 depth 2 (`▪`)；
        //    再验证撤销栈零污染：第 1 步撤销回退 Tab，第 2 步撤销回退 Shift+Tab 并恢复原 `  - 二级项` 与子项 `▪`/`•`。
        f.view.undoManager?.beginUndoGrouping()
        f.view.insertTab(nil)
        f.view.undoManager?.endUndoGrouping()
        f.layoutHost()
        #expect(f.view.string.contains("\n    - 二级项\n"))

        for _ in 0..<200 where f.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        f.view.undoManager?.undo()
        for _ in 0..<200 where f.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        f.layoutHost()
        #expect(f.view.string.contains("\n- 二级项\n"))
        let level4AfterUndo1 = try markerStartX(in: f.view, lineContaining: "四级项")
        #expect(level4AfterUndo1.text.trimmingCharacters(in: .whitespaces).hasPrefix("▪"))

        f.view.undoManager?.undo()
        for _ in 0..<200 where f.coordinator.styling.pending {
            try await Task.sleep(for: .milliseconds(5))
        }
        f.layoutHost()
        #expect(f.view.string == source)
        #expect(f.view.undoManager?.canUndo != true)
        let level4AfterUndo2 = try markerStartX(in: f.view, lineContaining: "四级项")
        #expect(level4AfterUndo2.text.trimmingCharacters(in: .whitespaces).hasPrefix("•"))
        #expect(abs(level4AfterUndo2.x - level4Before.x) <= 2.0)
        #expect(try await f.text() == source)

        await f.close()
    }
}
