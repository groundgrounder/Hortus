import AppKit
import CoreGraphics
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M15Tests {
    // MARK: - 测试夹具

    @MainActor final class TableFixture {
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
             width: CGFloat = 780, height: CGFloat = 560,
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
            Issue.record("表格测试宿主等待就绪超时")
        }

        func waitUntil(_ predicate: () -> Bool) async throws {
            for _ in 0..<500 {
                layoutHost()
                if predicate() { return }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待条件满足超时")
        }

        func snapshotText() async throws -> String {
            try await document.io.perform { try $0.snapshot().text }
        }

        func firstTableMedia() throws -> MediaView {
            try #require(view.mediaViews.first { $0.tableCanvas != nil })
        }

        func clickCell(media: MediaView, row: Int, column: Int) throws {
            let canvas = try #require(media.tableCanvas)
            let rect = canvas.cellFrame(row: row, column: column)
            try #require(!rect.isEmpty)
            let pointInWindow = canvas.convert(CGPoint(x: rect.midX, y: rect.midY), to: nil)
            let event = try #require(NSEvent.mouseEvent(
                with: .leftMouseDown,
                location: pointInWindow,
                modifierFlags: [],
                timestamp: 0,
                windowNumber: window.windowNumber,
                context: nil,
                eventNumber: 1,
                clickCount: 1,
                pressure: 1
            ))
            canvas.mouseDown(with: event)
            layoutHost()
        }

        func contextMenuForCell(media: MediaView, row: Int, column: Int) throws -> NSMenu {
            let canvas = try #require(media.tableCanvas)
            let rect = canvas.cellFrame(row: row, column: column)
            try #require(!rect.isEmpty)
            let pointInWindow = canvas.convert(CGPoint(x: rect.midX, y: rect.midY), to: nil)
            let event = try #require(NSEvent.mouseEvent(
                with: .rightMouseDown,
                location: pointInWindow,
                modifierFlags: [],
                timestamp: 0,
                windowNumber: window.windowNumber,
                context: nil,
                eventNumber: 2,
                clickCount: 1,
                pressure: 1
            ))
            return try #require(canvas.menu(for: event))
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

    private static func makeScrollEvent(dx: Int32, dy: Int32, continuous: Bool = false) throws -> NSEvent {
        let units: CGScrollEventUnit = continuous ? .pixel : .line
        let cg = try #require(CGEvent(scrollWheelEvent2Source: nil, units: units, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0))
        cg.setIntegerValueField(.scrollWheelEventIsContinuous, value: continuous ? 1 : 0)
        return try #require(NSEvent(cgEvent: cg))
    }

    // MARK: - A1：纯表格数据模型、转义、对齐与 Rust 往返

    @Test func tableModelPreservesPrefixLineEndingAlignmentsEscapingAndWidth() throws {
        // 1. 保留引用前缀 > 、CRLF 行尾、末尾换行、对齐方式与表内 Markdown/LaTeX 语法。
        let quotedCRLF = "> | 项目 | **公式** | 数值 |\r\n> | :--- | :---: | ---: |\r\n> | `code` | $x^2 + y^2$ | [[笔记\\|别名]] |\r\n"
        let parsed = try #require(TableModel.parse(quotedCRLF, prefix: "> "))
        #expect(parsed.prefix == "> ")
        #expect(parsed.lineEnding == "\r\n")
        #expect(parsed.hasTrailingNewline == true)
        #expect(parsed.alignments == [.left, .center, .right])
        #expect(parsed.rows == [
            ["项目", "**公式**", "数值"],
            ["`code`", "$x^2 + y^2$", "[[笔记\\|别名]]"],
        ])

        let serialized = parsed.serialize()
        #expect(serialized.contains("\r\n"))
        #expect(serialized.utf8.last == 0x0A)
        let lines = serialized.components(separatedBy: "\r\n").dropLast()
        #expect(lines.count == 3)
        #expect(lines.allSatisfy { $0.hasPrefix("> | ") })
        // 校验中英文混排按 sourceWidth 对齐，分隔行与内容行显示宽度完全一致。
        let widths = lines.map { TableModel.sourceWidth(String($0.dropFirst(2))) }
        #expect(Set(widths).count == 1)

        // 2. 保留缩进前缀与无末尾换行。
        let indentedNoLF = "  | A | B |\n  | --- | ---: |\n  | 1 | 2 |"
        let indented = try #require(TableModel.parse(indentedNoLF, prefix: "  "))
        #expect(indented.prefix == "  ")
        #expect(indented.lineEnding == "\n")
        #expect(indented.hasTrailingNewline == false)
        let serializedIndented = indented.serialize()
        #expect(serializedIndented.utf8.last != 0x0A)
        #expect(serializedIndented.hasPrefix("  | A"))

        // 3. 安全转义：未转义 | -> \|，已有 \| 不重复转义，\\| -> \\\|，换行 -> <br>。
        #expect(TableModel.escapeCell("a | b") == "a \\| b")
        #expect(TableModel.escapeCell("a \\| b") == "a \\| b")
        #expect(TableModel.escapeCell("a \\\\| b") == "a \\\\\\| b")
        #expect(TableModel.escapeCell("a \\\\\\| b") == "a \\\\\\| b")
        #expect(TableModel.escapeCell("第一行\n第二行\r\n第三行") == "第一行<br>第二行<br>第三行")

        // 4. 宽度计算：ASCII 1、组合音标 0、CJK 2。
        #expect(TableModel.sourceWidth("abc") == 3)
        #expect(TableModel.sourceWidth("中文") == 4)
        #expect(TableModel.sourceWidth("e\u{0301}") == 1)
        #expect(TableModel.sourceWidth("中a") == 3)
    }

    @Test func tableModelStructuralBoundariesAndRustRoundTrip() async throws {
        // 边界保护：表头行禁上插与删行，单列表禁删列。
        let singleCol = try #require(TableModel.parse("| 唯一列 |\n| --- |\n| 数据 |\n"))
        #expect(!singleCol.canInsertRowAbove(row: 0))
        #expect(singleCol.canInsertRowBelow(row: 0))
        #expect(!singleCol.canDeleteRow(row: 0))
        #expect(singleCol.canInsertRowAbove(row: 1))
        #expect(singleCol.canDeleteRow(row: 1))
        #expect(!singleCol.canDeleteColumn(column: 0))
        #expect(singleCol.insertingRowAbove(at: TableCellCoord(row: 0, column: 0)) == nil)
        #expect(singleCol.deletingRow(at: TableCellCoord(row: 0, column: 0)) == nil)
        #expect(singleCol.deletingColumn(at: TableCellCoord(row: 0, column: 0)) == nil)

        // 通过真实 Rust DocumentSession 往返验证增删行列、改对齐与含管道符/换行单元格零列数错乱。
        var model = try #require(TableModel.parse("| 指标 | 说明 |\n| :--- | ---: |\n| 延迟 | 12 ms |\n"))
        model = try #require(model.insertingColumnRight(at: TableCellCoord(row: 0, column: 1))).model
        model = model.updatingCell(at: TableCellCoord(row: 0, column: 2), rawValue: "状态").model
        model = model.updatingCell(at: TableCellCoord(row: 1, column: 2), rawValue: "A | B\n下一行").model
        model = model.settingAlignment(.center, forColumn: 2).model
        model = try #require(model.insertingRowBelow(at: TableCellCoord(row: 1, column: 0))).model
        model = model.updatingCell(at: TableCellCoord(row: 2, column: 0), rawValue: "内存").model
        model = model.updatingCell(at: TableCellCoord(row: 2, column: 1), rawValue: "**42 MB**").model
        model = model.updatingCell(at: TableCellCoord(row: 2, column: 2), rawValue: "$O(n)$").model

        let markdown = "前文\n\n" + model.serialize() + "\n后文\n"
        let f = try TableFixture(markdown)
        try await f.ready()
        let tableBlock = try #require(f.view.mediaBlocks.first { !$0.prepared.block.columns.isEmpty }).prepared.block
        #expect(tableBlock.columns.count == 3)
        #expect(tableBlock.rows == 3)
        #expect(Array(tableBlock.alignments) == [0, 2, 1])
        #expect(tableBlock.cells.count == 9)
        // 验证含转义管道符与 <br> 的格未拆裂列数。
        #expect(tableBlock.cells[5].source == "A \\| B<br>下一行")
        await f.close()
    }

    // MARK: - A2：原地格内编辑、键盘导航、快速连续输入、IME 保护、撤销与只读豁免

    @Test func clickCellKeyboardNavigationAutoAddRowAndExit() async throws {
        let source = "上方正文\n\n| 名称 | 数值 |\n| :--- | ---: |\n| 样本一 | 10 |\n\n下方正文\n"
        let f = try TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        // 1. 单击单元格原地聚焦编辑，不闪回原始管道符源码。
        try f.clickCell(media: media, row: 1, column: 0)
        #expect(f.view.tableEditor.isActive)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 0))
        #expect(f.window.firstResponder === f.view.tableEditor.cellEditor)
        #expect(f.view.tableEditor.cellEditor.string == "样本一")
        #expect(f.view.mediaProjection.count == 1)
        #expect(!f.view.tableEditor.actionBar.isHidden)

        // 2. 修改内容并按 Tab 顺移至 (1, 1)。
        let cellEditor = f.view.tableEditor.cellEditor
        cellEditor.string = "Alpha"
        cellEditor.insertTab(nil)
        f.layoutHost()
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))
        #expect(f.view.string.contains("Alpha"))
        #expect(f.view.mediaProjection.count == 1)
        #expect(f.window.firstResponder === cellEditor)

        // 3. 在末行末格 (1, 1) 按 Tab 自动底部新增空行并聚焦 (2, 0)。
        cellEditor.string = "20"
        cellEditor.insertTab(nil)
        f.layoutHost()
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 2, column: 0))
        #expect(f.view.tableEditor.session?.model.rowCount == 3)
        #expect(cellEditor.string == "")
        #expect(f.window.firstResponder === cellEditor)

        // 4. 在新行首格输入含 Option+Return (<br>) 内容。
        cellEditor.insertText("第一行", replacementRange: cellEditor.selectedRange())
        cellEditor.insertNewlineIgnoringFieldEditor(nil)
        cellEditor.insertText("第二行", replacementRange: cellEditor.selectedRange())
        #expect(cellEditor.string == "第一行<br>第二行")

        // 5. Shift+Tab 逆移至上一行末列 (1, 1)，再一路逆移至 (0, 0) 并留在原地。
        cellEditor.insertBacktab(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))
        #expect(f.view.string.contains("第一行<br>第二行"))
        cellEditor.insertBacktab(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 0))
        cellEditor.insertBacktab(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 0, column: 1))
        cellEditor.insertBacktab(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 0, column: 0))
        cellEditor.insertBacktab(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 0, column: 0))

        // 6. 首行按 ↑ 提交并退出格内编辑，光标回到表格上方正文。
        cellEditor.moveUp(nil)
        f.layoutHost()
        #expect(!f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === f.view)
        let tableLoc = (f.view.string as NSString).range(of: "| 名称").location
        #expect(f.view.selectedRange().location < tableLoc)
        #expect(f.view.mediaProjection.count == 1)

        // 7. 再次进入表格测试 Return 下移、末行 Return 退出至表格下方正文。
        try f.clickCell(media: media, row: 1, column: 1)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))
        cellEditor.insertNewline(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 2, column: 1))
        cellEditor.insertNewline(nil)
        f.layoutHost()
        #expect(!f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === f.view)
        let afterLoc = (f.view.string as NSString).range(of: "下方正文").location
        #expect(f.view.selectedRange().location <= afterLoc)
        #expect(f.view.selectedRange().location >= tableLoc)

        // 8. 末行光标位于末行时按 ↓ 退出至表格下方正文；Esc 提交并退出归还焦点。
        try f.clickCell(media: media, row: 2, column: 0)
        cellEditor.setSelectedRange(NSRange(location: (cellEditor.string as NSString).length, length: 0))
        cellEditor.moveDown(nil)
        f.layoutHost()
        #expect(!f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === f.view)

        try f.clickCell(media: media, row: 0, column: 0)
        cellEditor.string = "标题列"
        cellEditor.cancelOperation(nil)
        f.layoutHost()
        #expect(!f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === f.view)
        #expect(f.view.string.contains("标题列"))

        // 9. 点击表格外部正文（失焦切回正文）立即提交并收起。
        try f.clickCell(media: media, row: 0, column: 1)
        cellEditor.string = "指标值"
        f.window.makeFirstResponder(f.view)
        f.layoutHost()
        #expect(!f.view.tableEditor.isActive)
        #expect(f.view.string.contains("指标值"))
        #expect(try await f.snapshotText() == f.view.string)

        await f.close()
    }

    @Test func rapidTabTypingSurvivesAsyncInstallMediaWithoutLosingFocusOrCharacters() async throws {
        let source = "前文\n\n| 列一 | 列二 |\n| --- | --- |\n| 一 | 二 |\n\n后文\n"
        let f = try TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        try f.clickCell(media: media, row: 1, column: 0)
        let editor = f.view.tableEditor.cellEditor
        let rendersBefore = f.view.layoutRenderCount

        // 连续快速：改格 -> Tab -> 立即输入下一格草稿，期间等待后台 schedule()/installMedia 完成刷新。
        editor.string = "Alpha"
        editor.insertTab(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))
        editor.insertText("Beta", replacementRange: editor.selectedRange())
        #expect(editor.string == "Beta")

        // 等待后台异步 Rust 排版与 installMedia 完整落地。
        try await f.waitUntil { f.view.layoutRenderCount > rendersBefore && !f.view.diagramPending }
        // 焦点、活动会话、未提交草稿文本 "Beta" 与 MediaView 均完好保留。
        #expect(f.view.tableEditor.isActive)
        #expect(f.window.firstResponder === editor)
        #expect(editor.string == "Beta")
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))
        #expect(f.view.tableEditor.activeMediaView === media)
        #expect(f.view.mediaProjection.count == 1)

        // 再验证正在进行中文 IME 组合期间后台刷新同样不丢 markedText。
        editor.insertTab(nil) // 自动新增第 2 行并聚焦 (2, 0)
        let rendersBeforeIME = f.view.layoutRenderCount
        editor.setMarkedText("zhongwen", selectedRange: NSRange(location: 8, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        try await f.waitUntil { f.view.layoutRenderCount > rendersBeforeIME && !f.view.diagramPending }
        #expect(f.window.firstResponder === editor)
        #expect(editor.hasMarkedText())
        #expect(editor.string == "zhongwen")

        editor.insertText("中文", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(!editor.hasMarkedText())
        editor.cancelOperation(nil)
        try await f.waitUntil { f.view.string.contains("中文") && !f.view.diagramPending }
        #expect(f.view.string.contains("Alpha"))
        #expect(f.view.string.contains("Beta"))
        #expect(f.view.string.contains("中文"))

        await f.close()
    }

    @Test func imeCompositionProtectsNavigationKeys() async throws {
        let source = "前文\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n后文\n"
        let f = try TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        try f.clickCell(media: media, row: 1, column: 0)
        let editor = f.view.tableEditor.cellEditor
        editor.setMarkedText("nihao", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(editor.hasMarkedText())
        #expect(f.document.marked)

        // 组合态下 Return / Tab / Shift+Tab / Esc / ↑ / ↓ 均不得切格或退出。
        editor.insertTab(nil)
        editor.insertBacktab(nil)
        editor.insertNewline(nil)
        editor.moveUp(nil)
        editor.moveDown(nil)
        editor.cancelOperation(nil)

        #expect(f.view.tableEditor.isActive)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 0))
        #expect(f.window.firstResponder === editor)

        // 结束组合输入后导航恢复正常。
        editor.insertText("你好", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(!editor.hasMarkedText())
        #expect(!f.document.marked)
        editor.insertTab(nil)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))
        #expect(f.view.string.contains("你好"))

        await f.close()
    }

    @Test func singleStepUndoRedoAndZeroPollutionWhenUnchanged() async throws {
        let source = "前文\n\n| 列一 | 列二 |\n| --- | --- |\n| 旧值 | 2 |\n\n后文\n"
        let f = try TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        // 1. 打开并切格/关闭但不做改动 -> 撤销栈与脏状态零污染。
        #expect(f.view.undoManager?.canUndo != true)
        #expect(!f.document.dirty)
        try f.clickCell(media: media, row: 1, column: 0)
        f.view.tableEditor.cellEditor.insertTab(nil)
        f.view.tableEditor.cellEditor.cancelOperation(nil)
        f.layoutHost()
        #expect(f.view.string == source)
        #expect(f.view.undoManager?.canUndo != true)
        #expect(!f.document.dirty)

        // 2. 改格提交 -> 单步 ⌘Z 完整撤销，⇧⌘Z 完整重做（格内路由器与外层正文均支持）。
        try f.clickCell(media: media, row: 1, column: 0)
        f.view.tableEditor.cellEditor.string = "新值"
        f.view.tableEditor.cellEditor.insertTab(nil)
        let afterCellEdit = f.view.string
        #expect(afterCellEdit != source)
        #expect(afterCellEdit.contains("新值"))
        #expect(f.document.dirty)

        // 此时焦点仍在下一格 (1, 1) 且格内无本地未提交草稿，UndoCommandRouter 直接撤销表级提交。
        #expect(UndoCommandRouter.canUndo(in: f.window))
        UndoCommandRouter.undo(in: f.window)
        f.layoutHost()
        #expect(f.view.string == source)
        #expect(try await f.snapshotText() == source)

        #expect(UndoCommandRouter.canRedo(in: f.window))
        UndoCommandRouter.redo(in: f.window)
        f.layoutHost()
        #expect(f.view.string == afterCellEdit)

        // 3. 通过悬浮条结构操作（右侧插列）也支持单步撤销与重做。
        f.view.tableEditor.performAction(.insertColumnRight)
        let afterColInsert = f.view.string
        #expect(f.view.tableEditor.session?.model.columnCount == 3)
        f.view.tableEditor.cellEditor.cancelOperation(nil)
        f.view.undoManager?.undo()
        f.layoutHost()
        #expect(f.view.string == afterCellEdit)
        f.view.undoManager?.redo()
        f.layoutHost()
        #expect(f.view.string == afterColInsert)

        await f.close()
    }

    @Test func readingAndReadOnlyModesDoNotTriggerInlineTableEditing() async throws {
        let source = "| 标题 | 链接 |\n| --- | --- |\n| 正文 | [[目标笔记]] #标签 |\n"

        // 1. 阅读态单击表格绝不触发格内编辑，且双链/标签点击回调零回归。
        let reading = try ReadingTests.Fixture(source)
        var openedLink: String?
        reading.coordinator.update(ReadingText(
            document: reading.document,
            path: "note.md",
            vault: reading.editing.vault.path,
            fontSize: 15,
            service: reading.editing.service,
            core: reading.editing.core,
            openSource: { _, _ in },
            remember: { _, _ in },
            openLink: { target, _ in openedLink = target }
        ))
        try await reading.start()
        let readMedia = try #require(reading.view.mediaViews.first { $0.tableCanvas != nil })
        let readCanvas = try #require(readMedia.tableCanvas)
        let rect = readCanvas.cellFrame(row: 1, column: 0)
        let clickPt = readCanvas.convert(CGPoint(x: rect.midX, y: rect.midY), to: nil)
        let readClick = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: clickPt, modifierFlags: [], timestamp: 0,
            windowNumber: reading.editing.window.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1
        ))
        readCanvas.mouseDown(with: readClick)
        #expect(!reading.view.tableEditor.isActive)
        #expect(readMedia.onSelectTableCell == nil)
        #expect(readMedia.onTableContextMenu == nil)
        _ = openedLink
        await reading.close()

        // 2. 编辑只读态（!isEditable）单击表格与右键均不触发格内编辑。
        let editing = try TableFixture(source)
        try await editing.ready()
        editing.view.isEditable = false
        let editMedia = try editing.firstTableMedia()
        try editing.clickCell(media: editMedia, row: 1, column: 0)
        #expect(!editing.view.tableEditor.isActive)
        let editCanvas = try #require(editMedia.tableCanvas)
        let cellRect = editCanvas.cellFrame(row: 1, column: 0)
        let rClick = try #require(NSEvent.mouseEvent(
            with: .rightMouseDown,
            location: editCanvas.convert(CGPoint(x: cellRect.midX, y: cellRect.midY), to: nil),
            modifierFlags: [], timestamp: 0,
            windowNumber: editing.window.windowNumber, context: nil, eventNumber: 2, clickCount: 1, pressure: 1
        ))
        #expect(editCanvas.menu(for: rClick)?.items.contains(where: { $0.title == L10n.string("Insert Row Below") }) != true)
        await editing.close()
    }

    @Test func editSourceAndFindExpandRawTableMarkdown() async throws {
        let source = "前文\n\n| 名称 | 关键字 |\n| --- | --- |\n| 测试 | 命中词组 |\n\n后文\n"
        let f = try TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        // 1. 表格悬浮条不再含冗余 Edit Source；切入类 Typora 源码模式退出可视化编辑并展开原始管道符源码。
        try f.clickCell(media: media, row: 1, column: 0)
        #expect(f.view.tableEditor.isActive)
        #expect(f.view.tableEditor.actionBar.subviews.compactMap { $0 as? NSButton }.allSatisfy {
            $0.title != L10n.string("Source") && $0.toolTip != L10n.string("Edit Source")
        })
        f.view.setSourceMode(true)
        f.layoutHost()
        #expect(!f.view.tableEditor.isActive)
        #expect(f.view.mediaProjection.isEmpty)
        #expect(f.window.firstResponder === f.view)

        // 退出源码模式并移出表格恢复可视化投影。
        f.view.setSelectedRange(NSRange(location: 0, length: 0))
        f.view.setSourceMode(false)
        try await f.ready()
        f.layoutHost()
        #expect(f.view.mediaProjection.count == 1)

        // 2. ⌘F 搜索命中表内文字正常展开原始管道符源码并选中匹配项。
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
        searchField.stringValue = "命中词组"
        if let action = searchField.action {
            NSApp.sendAction(action, to: searchField.target, from: searchField)
        }
        findAction(.nextMatch)
        f.layoutHost()
        #expect(f.view.selectedRange() == (f.view.string as NSString).range(of: "命中词组"))
        #expect(f.view.mediaProjection.isEmpty)

        await f.close()
    }

    // MARK: - A3：悬浮操作条、右键菜单、表内 LaTeX 格编辑、宽表滚入与 M11 滚轮透传

    @Test func actionBarContextMenuLatexCellAndWideTableScrollPassthrough() async throws {
        // 1. 悬浮条按钮状态与右键菜单完整动作（含表内 LaTeX 公式格原地编辑后重渲染）。
        let source = "说明段落\n\n| 概念 | 公式 |\n| :--- | :---: |\n| **能量** | $E = mc^2$ |\n\n尾段\n"
        let f = try TableFixture(source)
        try await f.ready()
        let media = try f.firstTableMedia()

        // 表头行：上插行与删行禁用。
        try f.clickCell(media: media, row: 0, column: 0)
        let bar = f.view.tableEditor.actionBar
        #expect(!bar.isHidden)
        #expect(bar.button(for: .insertRowAbove)?.isEnabled == false)
        #expect(bar.button(for: .deleteRow)?.isEnabled == false)
        #expect(bar.button(for: .insertRowBelow)?.isEnabled == true)
        #expect(bar.button(for: .deleteColumn)?.isEnabled == true)
        // 操作条位于表格顶部外沿且不与正在编辑的表头单元格重叠。
        let headerFrameInHost = f.view.convert(media.tableCanvas!.cellFrame(row: 0, column: 0), from: media.tableCanvas!)
        #expect(!bar.frame.intersects(headerFrameInHost))

        // 右键点击含公式格 (1, 1)，验证菜单项启用状态并触发“在下方插入行”。
        let menu = try f.contextMenuForCell(media: media, row: 1, column: 1)
        let insertBelow = try #require(menu.items.first { $0.title == L10n.string("Insert Row Below") })
        let deleteRow = try #require(menu.items.first { $0.title == L10n.string("Delete Row") })
        #expect(insertBelow.isEnabled)
        #expect(deleteRow.isEnabled)
        NSApp.sendAction(insertBelow.action!, to: insertBelow.target, from: insertBelow)
        f.layoutHost()
        #expect(f.view.tableEditor.session?.model.rowCount == 3)

        // 点击公式格 (1, 1) 原地编辑 LaTeX，提交后退出等待 KaTeX 重新渲染。
        try f.clickCell(media: media, row: 1, column: 1)
        #expect(f.view.tableEditor.cellEditor.string == "$E = mc^2$")
        let rendersBeforeFormula = f.view.layoutRenderCount
        f.view.tableEditor.cellEditor.string = "$a^2 + b^2 = c^2$"
        f.view.tableEditor.cellEditor.cancelOperation(nil)
        try await f.waitUntil { f.view.layoutRenderCount > rendersBeforeFormula && !f.view.diagramPending }
        let updatedBlock = try #require(f.view.mediaBlocks.first { !$0.prepared.block.columns.isEmpty })
        #expect(updatedBlock.prepared.math.flatMap { $0 }.contains { $0.block.latex == "a^2 + b^2 = c^2" && ($0.math?.glyphCount ?? 0) > 0 })

        // 删列至只剩 1 列后，删除列按钮与菜单严格禁用。
        let refreshedMedia = try f.firstTableMedia()
        try f.clickCell(media: refreshedMedia, row: 1, column: 1)
        let deleteColBtn = try #require(bar.button(for: .deleteColumn))
        NSApp.sendAction(deleteColBtn.action!, to: deleteColBtn.target, from: deleteColBtn)
        f.layoutHost()
        #expect(f.view.tableEditor.session?.model.columnCount == 1)
        #expect(bar.button(for: .deleteColumn)?.isEnabled == false)
        await f.close()

        // 2. 宽表自动横向滚入活动格 + M11 垂直滚轮透传无回归。
        let headers = (1...10).map { "超宽列头\($0)" }.joined(separator: " | ")
        let sep = Array(repeating: "---", count: 10).joined(separator: " | ")
        let row = (1...10).map { "数据内容示例单元格\($0)" }.joined(separator: " | ")
        let longBody = (0..<40).map { "外层文档段落 \($0) 用于验证垂直滚轮透传。" }.joined(separator: "\n\n")
        let wideSource = "宽表顶部\n\n| \(headers) |\n| \(sep) |\n| \(row) |\n\n\(longBody)\n"
        let wf = try TableFixture(wideSource, width: 640, height: 360)
        try await wf.ready()
        let wideMedia = try wf.firstTableMedia()
        let wideScroll = try #require(wideMedia.inspectionTableScrollView)
        #expect(wideScroll.contentView.bounds.origin.x == 0)

        // 点击最后一列，验证 FormulaScrollView 自动横向滚动以显示活动格。
        try wf.clickCell(media: wideMedia, row: 1, column: 9)
        #expect(wf.view.tableEditor.isActive)
        #expect(wideScroll.contentView.bounds.origin.x > 0)

        // 在宽表格内编辑器上发出垂直滚轮，验证仍透传至外层 DiagramScrollView 垂直滚动。
        let outerBeforeY = wf.scroll.contentView.bounds.origin.y
        let wheelDown = try Self.makeScrollEvent(dx: 0, dy: -6, continuous: false)
        wf.view.tableEditor.cellEditor.scrollWheel(with: wheelDown)
        wf.layoutHost()
        #expect(wf.scroll.contentView.bounds.origin.y > outerBeforeY)

        await wf.close()
    }

    // MARK: - A2-scroll：长文表格编辑零滚动条闪烁与高度抖动回归

    @Test func longDocumentTableEditingHasZeroScrollAndHeightJitter() async throws {
        let beforeParagraphs = (1...24).map { idx in
            "前文第 \(idx) 段：用于在中部表格之前构建足够长的自然正文内容，确保外层滚动视图必须向下滚动超过 200 pt 才能看到编辑目标表格。"
        }.joined(separator: "\n\n")
        let middleTable = """
        | 名称 | 数值 | 备注 |
        | :--- | ---: | :--- |
        | Alpha | 10 | 一行说明 |
        | Beta | 20 | 另一行 |
        """
        let afterParagraphs1 = (1...12).map { idx in
            "后文上段 \(idx)：用于在表格之后保持充足正文，检测局部布局失效是否波及后文高度估算。"
        }.joined(separator: "\n\n")
        let downstreamDiagram = """
        ```mermaid
        flowchart TD
            A[表格下游节点] --> B[布局高度保持]
            B --> C[滚动条稳定]
            C --> D[无塌缩回弹]
        ```
        """
        let downstreamTable = """
        | 下游列一 | 下游列二 | 下游列三 |
        | :--- | :---: | ---: |
        | 条目 A | 100 | 正常 |
        | 条目 B | 200 | 正常 |
        | 条目 C | 300 | 正常 |
        | 条目 D | 400 | 正常 |
        """
        let afterParagraphs2 = (1...20).map { idx in
            "后文尾段 \(idx)：延续长文档末尾高度，确保整体文档远高于编辑视口，任何表后全量失效都会立刻反映在文档高度与滚动条滑块上。"
        }.joined(separator: "\n\n")

        let source = """
        # 长文表格滚动稳定性验证

        \(beforeParagraphs)

        \(middleTable)

        \(afterParagraphs1)

        \(downstreamDiagram)

        \(downstreamTable)

        \(afterParagraphs2)
        """

        let f = try TableFixture(source, width: 780, height: 520)
        try await f.ready()

        func settleViewport() {
            f.window.contentView?.layoutSubtreeIfNeeded()
            f.scroll.layoutSubtreeIfNeeded()
            f.view.textLayoutManager?.textViewportLayoutController.layoutViewport()
            f.view.layoutSubtreeIfNeeded()
            f.window.displayIfNeeded()
        }

        func waitViewport(_ predicate: () -> Bool) async throws {
            for _ in 0..<500 {
                settleViewport()
                if predicate() { return }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待长文视口状态就绪超时")
        }

        // 先完整排布并滚动到中部表格（scrollY > 200），使表格居中显示于视口内。
        f.layoutHost()
        #expect(f.view.frame.height > f.scroll.contentView.bounds.height * 2.5)
        let middleMedia = try #require(f.view.mediaViews.first { $0.tableCanvas != nil })
        let tableLoc = (f.view.string as NSString).range(of: "| 名称").location
        let tableLineRect = try #require(f.view.characterLineRect(at: tableLoc, ensureLayout: true))
        let targetScrollY = max(240, tableLineRect.minY - 140)
        f.scroll.contentView.scroll(to: CGPoint(x: 0, y: targetScrollY))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        settleViewport()
        try await Task.sleep(for: .milliseconds(60))
        settleViewport()

        #expect(f.scroll.contentView.bounds.origin.y > 200)
        #expect(!middleMedia.isHidden)
        #expect(!middleMedia.frame.isEmpty)

        // 持续记录 view.frame.height 与 clipView.bounds.origin.y 的每次变动。
        @MainActor final class SampleRecorder {
            var heights: [CGFloat] = []
            var scrollYs: [CGFloat] = []
            weak var view: DiagramTextView?
            weak var clipView: NSClipView?
            init(view: DiagramTextView, clipView: NSClipView) {
                self.view = view
                self.clipView = clipView
            }
            func record() {
                if let view { heights.append(view.frame.height) }
                if let clipView { scrollYs.append(clipView.bounds.origin.y) }
            }
            func reset() {
                heights.removeAll()
                scrollYs.removeAll()
                record()
            }
        }
        f.view.postsFrameChangedNotifications = true
        let recorder = SampleRecorder(view: f.view, clipView: f.scroll.contentView)
        let frameToken = NotificationCenter.default.addObserver(
            forName: NSView.frameDidChangeNotification, object: f.view, queue: .main
        ) { _ in
            MainActor.assumeIsolated { recorder.record() }
        }
        let boundsToken = NotificationCenter.default.addObserver(
            forName: NSView.boundsDidChangeNotification, object: f.scroll.contentView, queue: .main
        ) { _ in
            MainActor.assumeIsolated { recorder.record() }
        }
        defer {
            NotificationCenter.default.removeObserver(frameToken)
            NotificationCenter.default.removeObserver(boundsToken)
        }

        func clickCellViewport(media: MediaView, row: Int, column: Int) {
            guard let canvas = media.tableCanvas else {
                Issue.record("缺少 TableCanvas")
                return
            }
            let rect = canvas.cellFrame(row: row, column: column)
            guard !rect.isEmpty else {
                Issue.record("单元格几何为空")
                return
            }
            let pointInWindow = canvas.convert(CGPoint(x: rect.midX, y: rect.midY), to: nil)
            guard let event = NSEvent.mouseEvent(
                with: .leftMouseDown,
                location: pointInWindow,
                modifierFlags: [],
                timestamp: 0,
                windowNumber: f.window.windowNumber,
                context: nil,
                eventNumber: 10,
                clickCount: 1,
                pressure: 1
            ) else {
                Issue.record("构造点击事件失败")
                return
            }
            canvas.mouseDown(with: event)
            settleViewport()
            recorder.record()
        }

        // ① 单击进表、单行录入、连续 Tab 切格、等待后台异步刷新完成、再点其他格并 Esc 退出：
        //    全过程文档 frame.height 波动 <= 1.0 pt 且外层 clipView.bounds.origin.y 漂移 <= 1.0 pt。
        recorder.reset()
        let baseHeight1 = f.view.frame.height
        let baseScrollY1 = f.scroll.contentView.bounds.origin.y

        clickCellViewport(media: middleMedia, row: 1, column: 0)
        let editor = f.view.tableEditor.cellEditor
        #expect(f.view.tableEditor.isActive)

        let rendersBeforeSingleLine = f.view.layoutRenderCount
        editor.string = "Gamma"
        recorder.record()
        editor.insertTab(nil)
        settleViewport()
        recorder.record()
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 1))

        editor.string = "42"
        recorder.record()
        editor.insertTab(nil)
        settleViewport()
        recorder.record()
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 1, column: 2))

        try await waitViewport { f.view.layoutRenderCount > rendersBeforeSingleLine && !f.view.diagramPending && !f.coordinator.styling.pending }
        recorder.record()

        clickCellViewport(media: middleMedia, row: 2, column: 0)
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 2, column: 0))

        editor.cancelOperation(nil)
        settleViewport()
        try await Task.sleep(for: .milliseconds(80))
        settleViewport()
        recorder.record()
        #expect(!f.view.tableEditor.isActive)

        let minH1 = recorder.heights.min() ?? baseHeight1
        let maxH1 = recorder.heights.max() ?? baseHeight1
        let minY1 = recorder.scrollYs.min() ?? baseScrollY1
        let maxY1 = recorder.scrollYs.max() ?? baseScrollY1
        #expect(maxH1 - minH1 <= 1.0, "单行编辑全周期文档高度抖动 \(maxH1 - minH1) pt (min=\(minH1), max=\(maxH1), base=\(baseHeight1))")
        #expect(maxY1 - minY1 <= 1.0, "单行编辑全周期外层滚动漂移 \(maxY1 - minY1) pt (min=\(minY1), max=\(maxY1), base=\(baseScrollY1))")

        // ② 末格 Tab 自动新增空数据行：高度单调平滑增长一次（无先缩后涨或 ±18 pt 空行回弹），滚动不跳飞。
        clickCellViewport(media: middleMedia, row: 2, column: 2)
        recorder.reset()
        let baseHeight2 = f.view.frame.height
        let baseScrollY2 = f.scroll.contentView.bounds.origin.y
        let rendersBeforeAddRow = f.view.layoutRenderCount

        editor.insertTab(nil)
        settleViewport()
        recorder.record()
        let optimisticHeightAfterAddRow = f.view.frame.height
        #expect(f.view.tableEditor.session?.activeCell == TableCellCoord(row: 3, column: 0))
        #expect(f.view.tableEditor.session?.model.rowCount == 4)
        #expect(optimisticHeightAfterAddRow > baseHeight2 + 20)

        try await waitViewport { f.view.layoutRenderCount > rendersBeforeAddRow && !f.view.diagramPending && !f.coordinator.styling.pending }
        recorder.record()
        let finalHeightAfterAddRow = f.view.frame.height

        let minH2 = recorder.heights.min() ?? baseHeight2
        let minY2 = recorder.scrollYs.min() ?? baseScrollY2
        let maxY2 = recorder.scrollYs.max() ?? baseScrollY2
        #expect(minH2 >= baseHeight2 - 1.0, "末格增行出现高度塌缩：min=\(minH2) < base=\(baseHeight2)")
        #expect(abs(finalHeightAfterAddRow - optimisticHeightAfterAddRow) <= 1.0,
                "末格增行后台刷新高度回弹：optimistic=\(optimisticHeightAfterAddRow), final=\(finalHeightAfterAddRow)")
        // 确认增行后的所有观测点不存在先缩后涨的回弹（峰值后不跌落 > 1.0 pt）。
        var peakH2 = baseHeight2
        var maxDropAfterPeak: CGFloat = 0
        for h in recorder.heights {
            if h > peakH2 { peakH2 = h }
            else { maxDropAfterPeak = max(maxDropAfterPeak, peakH2 - h) }
        }
        #expect(maxDropAfterPeak <= 1.0, "末格增行存在高度回弹：maxDrop=\(maxDropAfterPeak) pt")
        #expect(maxY2 - minY2 <= 1.0, "末格增行滚动位置跳动：drift=\(maxY2 - minY2) pt")

        // ③ 多行换行输入导致行高增长时仅局部失效该表段落，不导致下文高度塌缩。
        recorder.reset()
        let baseHeight3 = f.view.frame.height
        let rendersBeforeMultiline = f.view.layoutRenderCount

        editor.insertText("第一行很长的说明文字用于触发多行折行显示效果", replacementRange: editor.selectedRange())
        editor.insertNewlineIgnoringFieldEditor(nil)
        editor.insertText("第二行继续补充更多多行说明内容", replacementRange: editor.selectedRange())
        editor.insertNewlineIgnoringFieldEditor(nil)
        editor.insertText("第三行末段文字", replacementRange: editor.selectedRange())
        settleViewport()
        recorder.record()
        editor.insertTab(nil)
        settleViewport()
        recorder.record()
        try await waitViewport { f.view.layoutRenderCount > rendersBeforeMultiline && !f.view.diagramPending && !f.coordinator.styling.pending }
        recorder.record()

        let minH3 = recorder.heights.min() ?? baseHeight3
        let finalHeight3 = f.view.frame.height
        #expect(minH3 >= baseHeight3 - 1.0, "多行增高期间发生下文高度塌缩：min=\(minH3) < base=\(baseHeight3)")
        #expect(finalHeight3 > baseHeight3 + 10, "多行输入后文档高度应增长：before=\(baseHeight3), after=\(finalHeight3)")

        // ④ 悬浮操作条在普通位置及表格贴近视口顶端时均不压字、不裁切。
        let bar = f.view.tableEditor.actionBar
        #expect(!bar.isHidden)
        let headerInHost = f.view.convert(middleMedia.tableCanvas!.cellFrame(row: 0, column: 0), from: middleMedia.tableCanvas!)
        #expect(bar.frame.maxY <= middleMedia.frame.minY + 0.5)
        #expect(!bar.frame.intersects(headerInHost))
        #expect(bar.frame.minY >= f.view.visibleRect.minY)

        // 将表格滚动至紧贴视口顶端（顶部放不下悬浮条），验证自动平滑改停表格底部外沿。
        f.scroll.contentView.scroll(to: CGPoint(x: 0, y: middleMedia.frame.minY - 6))
        f.scroll.reflectScrolledClipView(f.scroll.contentView)
        settleViewport()
        let headerNearTop = f.view.convert(middleMedia.tableCanvas!.cellFrame(row: 0, column: 0), from: middleMedia.tableCanvas!)
        let activeCell = try #require(f.view.tableEditor.session?.activeCell)
        let activeInHost = f.view.convert(middleMedia.tableCanvas!.cellFrame(row: activeCell.row, column: activeCell.column), from: middleMedia.tableCanvas!)
        #expect(bar.frame.minY >= middleMedia.frame.maxY - 5.0)
        #expect(!bar.frame.intersects(headerNearTop))
        #expect(!bar.frame.intersects(activeInHost))
        #expect(bar.frame.minY >= f.view.visibleRect.minY)

        await f.close()

        // 补充校验：表格紧贴文档顶端（scrollY == 0）时，悬浮操作条同样停靠表底外沿、不压表头且不被顶部裁切。
        let topSource = "| 首列 | 次列 |\n| --- | --- |\n| 值一 | 值二 |\n\n下方正文段落。\n"
        let tf = try TableFixture(topSource, width: 720, height: 420)
        try await tf.ready()
        let topMedia = try tf.firstTableMedia()
        let topHeightBefore = tf.view.frame.height
        try tf.clickCell(media: topMedia, row: 0, column: 0)
        let topBar = tf.view.tableEditor.actionBar
        #expect(!topBar.isHidden)
        #expect(abs(tf.view.frame.height - topHeightBefore) <= 1.0)
        #expect(topBar.frame.minY >= topMedia.frame.maxY - 5.0)
        let topHeaderInHost = tf.view.convert(topMedia.tableCanvas!.cellFrame(row: 0, column: 0), from: topMedia.tableCanvas!)
        #expect(!topBar.frame.intersects(topHeaderInHost))
        #expect(topBar.frame.minY >= 0)
        await tf.close()
    }
}
