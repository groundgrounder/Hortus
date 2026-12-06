import AppKit
import HortusApple
import HortusCore
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M16Tests {
    private func ready(_ fixture: EditingTests.Fixture) async throws {
        try await fixture.ready()
        for _ in 0..<500 {
            if !fixture.coordinator.styling.pending {
                fixture.layoutHost()
                return
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        Issue.record("等待编辑态排版超时")
    }

    private func offset(_ needle: String, in text: String) throws -> Int {
        let location = (text as NSString).range(of: needle).location
        try #require(location != NSNotFound, "缺少样本片段 \(needle)")
        return location
    }

    private func select(_ needle: String, in view: DiagramTextView) throws {
        view.setSelectedRange(NSRange(location: try offset(needle, in: view.string), length: 0))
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

    private func click(_ fixture: EditingTests.Fixture, at offset: Int) throws {
        let frame = try fragment(fixture.view, at: offset).layoutFragmentFrame
        let point = fixture.view.convert(NSPoint(x: frame.minX + fixture.view.textContainerInset.width + 8,
                                                y: frame.minY + fixture.view.textContainerInset.height + 8), to: nil)
        let event = try #require(NSEvent.mouseEvent(with: .leftMouseDown, location: point, modifierFlags: [],
            timestamp: 0, windowNumber: fixture.window.windowNumber, context: nil, eventNumber: 0,
            clickCount: 1, pressure: 1))
        try #require(fixture.view.openCollapsedTypography(at: event))
    }

    @Test func renderedParagraphHeightsAndGapsMatchWithinTwoPoints() async throws {
        let source = """
        ---
        title: Layout
        status: Draft
        ---
        # Heading One

        First body row with **strong text** and 漢字.
        Continuation of the first paragraph.

        ## Heading Two

        - Parent item
          - Nested item
            1. Ordered child
            2. Second child
          - [ ] Task item

        ### Heading Three

        > Quoted opening
        >
        > - Quoted parent
        >   - Quoted child

        #### Heading Four

        ```swift
        let a = 1
        let b = 2
        ```

        Parking line

        """
        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        try await ready(editing)
        try select("Parking line", in: editing.view)
        editing.layoutHost()
        try await reading.start()
        let markers = ["---", "# Heading One", "First body", "Continuation", "## Heading Two",
                       "- Parent item", "- Nested item", "1. Ordered child", "2. Second child",
                       "- [ ] Task item", "### Heading Three", "> Quoted opening", ">\n> - Quoted",
                       "> - Quoted parent", ">   - Quoted child", "#### Heading Four", "let a", "let b"]
        var last: (CGRect, CGRect)?
        var maxHeight: CGFloat = 0
        var maxGap: CGFloat = 0
        for marker in markers {
            let start = try offset(marker, in: source)
            let edit = try fragment(editing.view, at: start)
            let display = reading.coordinator.displayPosition(source: start)
            let read = try fragment(reading.view, at: display)
            let bounds = (edit.layoutFragmentFrame, read.layoutFragmentFrame)
            if marker.hasPrefix(">\n") {
                #expect(edit.sourceMask & 64 != 0 && read.sourceMask & 64 != 0)
                #expect(!edit.quoteHead && !edit.quoteTail && !read.quoteHead && !read.quoteTail)
            }
            let height = abs(bounds.0.height - bounds.1.height)
            maxHeight = max(maxHeight, height)
            #expect(height <= 2, "行高 \(marker) \(bounds)")
            if let last {
                let gap = abs((bounds.0.minY - last.0.maxY) - (bounds.1.minY - last.1.maxY))
                maxGap = max(maxGap, gap)
                #expect(gap <= 2, "块距 \(marker) \(gap) \(bounds)")
            }
            last = bounds
        }
        print("M16 typography max_height_delta_pt=\(maxHeight) max_gap_delta_pt=\(maxGap)")
        await reading.close()
        await editing.close()
    }

    @Test func prefetchedStylesDoNotConsumeTypographyBeforeTheEditorLoads() async throws {
        let source = "---\ntitle: Draft\n---\n# Sample\n\nSee[^a].\n\n[^a]: A public definition.\n"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        let view = DiagramTextView(diagramLayout: true)
        let styling = SourceStyling()
        view.sourceStyling = styling
        f.document.initialSourceStyles = SourceStyling.request(f.document.io, since: .max, force: true)
        styling.schedule(view: view, document: f.document, size: 15, force: true)
        for _ in 0..<500 where styling.pending { try await Task.sleep(for: .milliseconds(5)) }
        try #require(!styling.pending)
        view.string = source
        view.sourceUTF16Length = source.utf16.count
        view.setSelectedRange(NSRange(location: view.sourceUTF16Length, length: 0))
        styling.schedule(view: view, document: f.document, size: 15, force: true)
        for _ in 0..<500 where styling.pending { try await Task.sleep(for: .milliseconds(5)) }
        try #require(!styling.pending)
        #expect(view.collapsedTypography.first?.properties == "title: Draft")
        #expect(view.editingTypography.footnotes.count == 2)
        #expect(view.string == source)
        view.tearDownForRemoval()
        await f.close()
    }

    @Test func propertiesAndFencesExpandOnClickSelectionAndArrows() async throws {
        let source = "---\ntitle: Public sample\n---\n# Heading\n\n~~~swift\nlet probe = 42\n~~~\n\n```\n```\n\nParking"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        try select("Parking", in: f.view)
        f.layoutHost()
        let code = try offset("let probe", in: source)
        let fence = try offset("~~~swift", in: source)
        #expect(f.view.collapsedTypography.count == 2)
        let properties = try fragment(f.view, at: 0)
        #expect(properties.propertiesLine?.string == EditingTypography.properties("title: Public sample"))
        #expect(try fragment(f.view, at: fence).replacement == .zero)
        #expect(try fragment(f.view, at: code).codeBlockHead)
        #expect(try fragment(f.view, at: code).codeBlockTail)
        try click(f, at: 0)
        #expect(f.view.collapsedTypography.allSatisfy { $0.properties == nil })
        #expect(try paragraph(f.view, at: 0).string == "---\n")
        try select("# Heading", in: f.view)
        f.view.moveUp(nil)
        #expect(f.view.collapsedTypography.allSatisfy { $0.properties == nil })
        try select("Parking", in: f.view)
        f.layoutHost()
        // M17 新契约：非源码模式下进入代码正文不退回裸露围栏源码，上下方向键越过隐藏围栏平滑进出。
        f.view.setSelectedRange(NSRange(location: code, length: 0))
        f.layoutHost()
        #expect(f.view.collapsedTypography.count == 2)
        #expect(try fragment(f.view, at: fence).replacement == .zero)
        try select("Parking", in: f.view)
        f.view.setSelectedRange(NSRange(location: fence - 1, length: 0))
        f.view.moveDown(nil)
        #expect(f.view.selectedRange().location == code)
        #expect(try fragment(f.view, at: fence).replacement == .zero)
        f.view.moveDown(nil)
        #expect(f.view.selectedRange().location > code)
        #expect(f.view.string == source)
        #expect(f.view.textStorage?.length == source.utf16.count)
        #expect(f.view.undoManager?.canUndo == false)
        let title = try offset("Public sample", in: source)
        f.view.setSelectedRange(NSRange(location: title, length: 13))
        f.view.insertText("Edited sample", replacementRange: f.view.selectedRange())
        try await ready(f)
        #expect(f.view.string.contains("Edited sample"))
        f.view.undoManager?.undo()
        try await ready(f)
        #expect(f.view.string == source)
        #expect(try await f.text() == source)
        await f.close()
    }

    @Test func findRevealsFoldedSourceMatches() async throws {
        let source = "---\ntitle: property-needle\n---\n# Heading\n\n```swift\nlet fenceNeedle = 7\n```\n\n%% comment-needle %%\n\nParking"
        let f = try EditingTests.Fixture(source)
        try await ready(f)
        try select("Parking", in: f.view)
        func findAction(_ action: NSTextFinder.Action) {
            let item = NSMenuItem()
            item.tag = action.rawValue
            f.view.performFindPanelAction(item)
        }
        func textFields(in view: NSView) -> [NSTextField] {
            (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap(textFields)
        }
        findAction(.showFindInterface)
        let bar = try #require(f.scroll.findBarView)
        let field = try #require(textFields(in: bar).first { $0.isEditable })
        for needle in ["property-needle", "```swift", "fenceNeedle", "comment-needle"] {
            field.stringValue = needle
            if let action = field.action { NSApp.sendAction(action, to: field.target, from: field) }
            findAction(.nextMatch)
            f.layoutHost()
            let range = (source as NSString).range(of: needle)
            #expect(f.view.selectedRange() == range)
            if needle == "fenceNeedle" {
                // 代码正文命中留在原位高亮，不展开隐藏开/闭围栏行。
                #expect(f.view.collapsedTypographyBlock(at: range.location) != nil)
            } else {
                #expect(f.view.collapsedTypographyBlock(at: range.location) == nil)
            }
        }
        #expect(f.view.string == source)
        #expect(f.view.undoManager?.canUndo == false)
        await f.close()
    }

    @Test func commentsFootnotesAndCalloutTitlesShareReadingProjection() async throws {
        let source = """
        > [!note] Public title
        > Callout body

        > [!warning]

        Before %%comment😀%% after <!--hidden--> end[^b] and also[^a].
        <!-- folded line -->
        Next paragraph.

        [^a]: First definition
        [^b]: Second definition

        Parking
        """
        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        try await ready(editing)
        try select("Parking", in: editing.view)
        try await reading.start()
        let row = try offset("Before", in: source)
        let projected = try paragraph(editing.view, at: row)
        let read = try paragraph(reading.view, at: reading.coordinator.displayPosition(source: row))
        #expect(projected.string.replacingOccurrences(of: "\u{2060}", with: "") == read.string)
        let comment = try offset("<!-- folded line -->", in: source)
        #expect(try fragment(editing.view, at: comment).replacement == .zero)
        editing.view.setSelectedRange(NSRange(location: comment, length: "<!-- folded line -->".utf16.count))
        #expect(try paragraph(editing.view, at: comment).string == "<!-- folded line -->\n")
        let board = NSPasteboard.withUniqueName()
        board.declareTypes(editing.view.writablePasteboardTypes, owner: nil)
        #expect(editing.view.writeSelection(to: board, types: editing.view.writablePasteboardTypes))
        #expect(board.string(forType: .string) == "<!-- folded line -->")
        try select("Parking", in: editing.view)
        #expect(editing.view.undoManager?.canUndo == false)
        for (title, expectedKind) in [("Public title", CalloutKind.note), ("Warning", CalloutKind.warning)] {
            let location = try offset(title, in: reading.view.string)
            let attributes = try paragraph(reading.view, at: location).attributes(at: 0, effectiveRange: nil)
            #expect(attributes[.foregroundColor] as? NSColor == CalloutTheme.dynamicTitleColor(for: expectedKind))
            #expect(attributes[.calloutTitleKind] as? String == expectedKind.rawValue)
        }
        #expect(reading.view.string.contains("[2] First definition"))
        #expect(reading.view.string.contains("[1] Second definition"))
        await reading.close()
        await editing.close()
    }

    @Test func standaloneImageUsesTheOriginalLineAndPreservesSourceMapping() async throws {
        let source = "Before 😀\n\n![Image](sample.png)\n\nAfter 照片\n\nParking"
        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        try MediaTests.writeImage(editing.vault.appendingPathComponent("sample.png"))
        try MediaTests.writeImage(reading.editing.vault.appendingPathComponent("sample.png"))
        try await ready(editing)
        try select("Parking", in: editing.view)
        try await reading.start()
        #expect(reading.view.string == "Before 😀\n\n\u{fffc}\n\nAfter 照片\n\nParking")
        for marker in ["Before", "![Image]", "After", "照片"] {
            let sourcePosition = try offset(marker, in: source)
            let displayPosition = reading.coordinator.displayPosition(source: sourcePosition)
            #expect(reading.coordinator.sourcePosition(at: displayPosition) == sourcePosition)
            let editFrame = try fragment(editing.view, at: sourcePosition).layoutFragmentFrame
            let readFrame = try fragment(reading.view, at: displayPosition).layoutFragmentFrame
            #expect(abs(editFrame.minY - readFrame.minY) <= 2)
            #expect(abs(editFrame.height - readFrame.height) <= 2)
        }
        await reading.close()
        await editing.close()
    }
    @Test func unresolvedLinksRefreshWhenTheIndexChangesWithoutEditingText() async throws {
        let source = "See [[known]] and [[missing|missing alias]].\n\nParking"
        let editing = try EditingTests.Fixture(source)
        let reading = try ReadingTests.Fixture(source)
        for vault in [editing.vault, reading.editing.vault] {
            try "# Known".write(to: vault.appendingPathComponent("known.md"), atomically: true, encoding: .utf8)
        }
        let editingHandle = try editing.core.openVault(path: editing.vault.path)
        let readingHandle = try reading.editing.core.openVault(path: reading.editing.vault.path)
        defer { editingHandle.close(); readingHandle.close() }
        editingHandle.updateSearchIndex(upserted: ["known.md"], removed: [])
        readingHandle.updateSearchIndex(upserted: ["known.md"], removed: [])
        func update(_ version: Int) {
            editing.coordinator.update(NoteText(text: source, path: editing.path, vault: editing.vault.path,
                fontSize: 15, service: editing.service, core: editing.core, document: editing.document,
                remember: { _, _ in }, knowledgeHandle: editingHandle, knowledgeVersion: version))
        }
        func mask(_ view: DiagramTextView, at location: Int) throws -> UInt32 {
            let line = (view.string as NSString).lineRange(for: NSRange(location: location, length: 0))
            let attributed = try paragraph(view, at: location)
            return attributed.attribute(.sourceStyle, at: location - line.location, effectiveRange: nil) as? UInt32 ?? 0
        }
        func waitForUnresolved(_ expected: Bool, at location: Int) async throws {
            for _ in 0..<500 {
                if try (mask(editing.view, at: location) & (1 << 19) != 0) == expected { return }
                try await Task.sleep(for: .milliseconds(10))
            }
            Issue.record("等待双链失效样式刷新超时")
        }
        update(1)
        try await ready(editing)
        try select("Parking", in: editing.view)
        let missing = try offset("missing alias", in: source)
        try await waitForUnresolved(true, at: missing)
        try await reading.start(knowledgeHandle: readingHandle)
        let readingMissing = try offset("missing alias", in: reading.view.string)
        #expect(try mask(editing.view, at: missing) == mask(reading.view, at: readingMissing))
        let resolved = try offset("known", in: source)
        #expect(try mask(editing.view, at: resolved) & (1 << 19) == 0)
        try "# Restored".write(to: editing.vault.appendingPathComponent("missing.md"), atomically: true, encoding: .utf8)
        editingHandle.updateSearchIndex(upserted: ["missing.md"], removed: [])
        update(2)
        try await waitForUnresolved(false, at: missing)
        #expect(editing.view.string == source)
        #expect(editing.view.undoManager?.canUndo == false)
        await reading.close()
        await editing.close()
    }

}
