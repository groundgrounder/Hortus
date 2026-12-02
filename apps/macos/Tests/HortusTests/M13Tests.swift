import AppKit
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M13Tests {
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
        let firstLineBodyX = lines[0].typographicBounds.minX + lines[0].locationForCharacter(at: localBodyOffset).x
        let secondLineStartX = lines[1].typographicBounds.minX + lines[1].locationForCharacter(at: lines[1].characterRange.location).x
        #expect(firstLineBodyX > 4, "列表前缀应具有正宽度: \(needle)")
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
        // 15 pt 基线
        #expect(MacTypography.bodyLineSpacing(fontSize: 15) == 7)
        #expect(MacTypography.codeBlockLineSpacing(fontSize: 15) == 5)
        #expect(MacTypography.headingSpacing(level: 1, fontSize: 15) == (18, 10))
        #expect(MacTypography.headingSpacing(level: 2, fontSize: 15) == (16, 8))
        #expect(MacTypography.headingSpacing(level: 3, fontSize: 15) == (12, 6))
        #expect(MacTypography.headingSpacing(level: 4, fontSize: 15) == (10, 4))

        // 12 pt / 20 pt 自适应缩放
        #expect(MacTypography.bodyLineSpacing(fontSize: 12) == 6)
        #expect(MacTypography.bodyLineSpacing(fontSize: 20) == 9)
        #expect(MacTypography.codeBlockLineSpacing(fontSize: 12) == 4)
        #expect(MacTypography.codeBlockLineSpacing(fontSize: 20) == 6)

        // 阅读态 vs 编辑态段距协调，行内代码保持正文行距
        let readingBody = MacTypography.paragraphStyle(for: 0, fontSize: 15, isReading: true)
        let editingBody = MacTypography.paragraphStyle(for: 0, fontSize: 15, isReading: false)
        let inlineCode = MacTypography.paragraphStyle(for: 16, fontSize: 15, isReading: true)
        let codeBlock = MacTypography.paragraphStyle(for: 32, fontSize: 15, isReading: true)
        #expect(readingBody.lineSpacing == 7)
        #expect(readingBody.paragraphSpacing >= 6 && readingBody.paragraphSpacing <= 8)
        #expect(MacTypography.readingListParagraphSpacing(fontSize: 15) >= 3 && MacTypography.readingListParagraphSpacing(fontSize: 15) <= 4)
        #expect(editingBody.lineSpacing == 7)
        #expect(editingBody.paragraphSpacing >= 0 && editingBody.paragraphSpacing <= 2)
        #expect(inlineCode.lineSpacing == 7)
        #expect(codeBlock.lineSpacing == 5)
        #expect(codeBlock.paragraphSpacing == 0)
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
}
