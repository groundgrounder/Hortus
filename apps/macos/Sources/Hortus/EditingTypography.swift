import AppKit
import HortusApple

struct EditingTypography: Equatable, Sendable {
    struct Block: Hashable, Sendable {
        let range: NSRange
        let hidden: [NSRange]
        let properties: String?
        let codeBlock: CodeBlockDescriptor?

        nonisolated init(range: NSRange, hidden: [NSRange], properties: String?, codeBlock: CodeBlockDescriptor? = nil) {
            self.range = range
            self.hidden = hidden
            self.properties = properties
            self.codeBlock = codeBlock
        }

        nonisolated var isFencedCode: Bool { codeBlock != nil }
    }

    var blocks: [Block] = []
    var footnotes: [Int: Footnote] = [:]

    struct Footnote: Equatable, Sendable {
        let length: Int
        let display: String
    }

    nonisolated init() {}

    nonisolated init(
        text: String,
        runs: [SourceStyleRun],
        reading: ReadingViewModel?,
        precomputedCodeBlocks: [CodeBlockDescriptor]? = nil
    ) {
        let source = text as NSString
        if text.hasPrefix("---\n") || text.hasPrefix("---\r\n") {
            let first = source.lineRange(for: NSRange(location: 0, length: 0))
            var fields: [String] = []
            var offset = NSMaxRange(first)
            while offset < source.length {
                let line = source.lineRange(for: NSRange(location: offset, length: 0))
                let raw = source.substring(with: line)
                let field = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                if (field == "---" || field == "..."), raw.hasPrefix(field) {
                    let range = NSRange(location: 0, length: NSMaxRange(line))
                    blocks.append(Block(range: range, hidden: [range], properties: fields.joined(separator: "  ·  ")))
                    break
                }
                if !field.isEmpty { fields.append(field) }
                offset = NSMaxRange(line)
            }
        }
        if let precomputedCodeBlocks {
            for descriptor in precomputedCodeBlocks
            where descriptor.isFenced
                && descriptor.isTopLevel
                && descriptor.closingLine.length > 0
                && descriptor.bodyRange.length > 0 {
                blocks.append(Block(
                    range: descriptor.range,
                    hidden: [descriptor.openingLine, descriptor.closingLine],
                    properties: nil,
                    codeBlock: descriptor
                ))
            }
        }
        let mask: SourceStyleMask = precomputedCodeBlocks == nil ? [.fencedCode, .comment] : [.comment]
        var commentLines: [Int: [NSRange]] = [:]
        var index = 0
        while index < runs.count {
            let run = runs[index]
            let kind = SourceStyleMask(rawValue: run.mask).intersection(mask)
            index += 1
            guard !kind.isEmpty else { continue }
            var end = Int(run.start + run.length)
            while index < runs.count,
                  SourceStyleMask(rawValue: runs[index].mask).intersection(mask) == kind,
                  Int(runs[index].start) == end {
                end += Int(runs[index].length)
                index += 1
            }
            let range = NSRange(location: Int(run.start), length: end - Int(run.start))
            guard end <= source.length, range.length > 0 else { continue }
            switch kind {
            case .fencedCode:
                var cursor = range.location
                while cursor < end {
                    let first = source.lineRange(for: NSRange(location: cursor, length: 0))
                    let nextAfterFirst = NSMaxRange(first)
                    guard nextAfterFirst > cursor else { break }
                    let opening = source.substring(with: first)
                    guard let openInfo = CodeSyntaxHighlighter.parseOpeningFence(line: opening) else {
                        cursor = nextAfterFirst
                        continue
                    }
                    var closeLine: NSRange?
                    var closeInfo: CodeSyntaxHighlighter.ClosingFenceInfo?
                    var scan = nextAfterFirst
                    while scan < end {
                        let lineRange = source.lineRange(for: NSRange(location: scan, length: 0))
                        let nextScan = NSMaxRange(lineRange)
                        guard nextScan > scan else { break }
                        let raw = source.substring(with: lineRange)
                        if let matched = CodeSyntaxHighlighter.parseClosingFence(
                            line: raw,
                            fenceChar: openInfo.fenceChar,
                            minCount: openInfo.fenceCount
                        ) {
                            closeLine = lineRange
                            closeInfo = matched
                            break
                        }
                        scan = nextScan
                    }
                    guard let last = closeLine, let closeInfo else {
                        break
                    }
                    cursor = NSMaxRange(last)
                    guard openInfo.isTopLevel, closeInfo.isTopLevel,
                          openInfo.language?.lowercased() != "mermaid",
                          nextAfterFirst < last.location else { continue }
                    let body = NSRange(location: nextAfterFirst, length: last.location - nextAfterFirst)
                    let fullRange = NSUnionRange(first, last)
                    let descriptor = CodeBlockDescriptor(
                        range: fullRange,
                        openingLine: first,
                        closingLine: last,
                        bodyRange: body,
                        language: openInfo.language,
                        fenceChar: openInfo.fenceChar,
                        fenceCount: openInfo.fenceCount,
                        isFenced: true,
                        isTopLevel: true
                    )
                    blocks.append(Block(range: fullRange, hidden: [first, last], properties: nil, codeBlock: descriptor))
                }
            case .comment:
                let comment = Self.commentRange(around: range, in: source)
                let end = NSMaxRange(comment)
                var current = source.lineRange(for: NSRange(location: comment.location, length: 0)).location
                while current < end {
                    let line = source.lineRange(for: NSRange(location: current, length: 0))
                    commentLines[line.location, default: []].append(NSIntersectionRange(comment, line))
                    current = NSMaxRange(line)
                }
            default: break
            }
        }
        for (start, comments) in commentLines {
            let line = source.lineRange(for: NSRange(location: start, length: 0))
            var current = start
            var pure = true
            for comment in comments {
                let gap = NSRange(location: current, length: max(0, comment.location - current))
                if !source.substring(with: gap).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    pure = false
                    break
                }
                current = max(current, NSMaxRange(comment))
            }
            let trailing = NSRange(location: current, length: NSMaxRange(line) - current)
            if pure, source.substring(with: trailing).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                blocks.append(Block(range: line, hidden: [line], properties: nil))
            }
        }
        blocks.sort { $0.range.location < $1.range.location }
        guard let reading else { return }
        let display = reading.text as NSString
        for block in reading.blocks {
            for index in block.runRange {
                let run = reading.run(at: index)
                guard SourceStyleMask(rawValue: run.mask).contains(.footnote), run.length <= run.sourceLength else { continue }
                let start = Int(block.sourceStart + run.sourceStart)
                let value = display.substring(with: NSRange(location: Int(block.displayStart + run.start), length: Int(run.length)))
                footnotes[start] = Footnote(length: Int(run.sourceLength), display: value)
            }
        }
    }

    nonisolated static func commentRange(around inner: NSRange, in text: NSString) -> NSRange {
        var start = inner.location
        var end = NSMaxRange(inner)
        for marker in ["<!--", "%%"] {
            let length = marker.utf16.count
            if start >= length, text.substring(with: NSRange(location: start - length, length: length)) == marker {
                start -= length
                break
            }
        }
        for marker in ["-->", "%%"] {
            let length = marker.utf16.count
            if end + length <= text.length, text.substring(with: NSRange(location: end, length: length)) == marker {
                end += length
                break
            }
        }
        return NSRange(location: start, length: end - start)
    }

    nonisolated static func properties(_ fields: String) -> String {
        L10n.string("Properties") + "  " + fields
    }
}

@MainActor
extension DiagramTextView {
    func installEditingTypography(_ next: EditingTypography, invalidate: Bool = true) {
        guard next != editingTypography else { return }
        let previous = editingTypography
        editingTypography = next
        let changedFootnotes = next.footnotes.filter { previous.footnotes[$0.key] != $0.value }
            .merging(previous.footnotes.filter { next.footnotes[$0.key] == nil }, uniquingKeysWith: { first, _ in first })
        updateTypographyProjection(invalidate: invalidate, additional: changedFootnotes.map {
            NSRange(location: $0.key, length: $0.value.length)
        })
    }

    func updateTypographyProjection(invalidate: Bool, additional: [NSRange] = [], editing target: NSRange? = nil) {
        guard !editingTypography.blocks.isEmpty || !collapsedTypography.isEmpty || !additional.isEmpty,
              !compositionActive, let storage = textStorage else { return }
        var selections = selectedRanges.map(\.rangeValue)
        if let target { selections.append(target) }
        let last = storage.length > 0 ? storage.mutableString.character(at: storage.length - 1) : 0x0A
        let next = isLivePreviewDocument ? editingTypography.blocks.filter { block in
            if blocks.contains(where: { $0.prepared != nil && NSIntersectionRange($0.range, block.range).length > 0 }) {
                return false
            }
            if block.isFencedCode {
                // 非源码模式下，光标/选区位于代码正文内部始终保持围栏折叠，仅当选区触及开/闭围栏行时才显露。
                return !selections.contains { selection in
                    block.hidden.contains { fenceLine in
                        if selection.length > 0 { return NSIntersectionRange(selection, fenceLine).length > 0 }
                        if NSLocationInRange(selection.location, fenceLine) { return true }
                        return selection.location == storage.length && NSMaxRange(fenceLine) == storage.length
                            && last != 0x0A && last != 0x0D
                    }
                }
            }
            return !selections.contains { selection in
                if selection.length > 0 { return NSIntersectionRange(selection, block.range).length > 0 }
                if NSLocationInRange(selection.location, block.range) { return true }
                return selection.location == storage.length && NSMaxRange(block.range) == storage.length
                    && last != 0x0A && last != 0x0D
            }
        } : []
        let old = collapsedTypography
        guard next != old || !additional.isEmpty else { return }
        collapsedTypography = next
        updateProjectionRanges()
        guard invalidate, let diagramStorage else { return }
        let changed = Set(old).symmetricDifference(next)
        let ranges = LivePreviewProjection.normalize(changed.map(\.range) + additional, limit: storage.length)
        guard !ranges.isEmpty else { return }
        diagramStorage.performEditingTransaction {
            for range in ranges where range.length > 0 {
                storage.edited(.editedAttributes, range: range, changeInLength: 0)
            }
        }
        needsLayout = true
        needsDisplay = true
    }

    func collapsedTypographyBlock(at offset: Int) -> EditingTypography.Block? {
        guard isLivePreviewDocument else { return nil }
        var lower = 0, upper = collapsedTypography.count
        while lower < upper {
            let mid = (lower + upper) / 2
            if NSMaxRange(collapsedTypography[mid].range) <= offset { lower = mid + 1 }
            else { upper = mid }
        }
        guard lower < collapsedTypography.count, NSLocationInRange(offset, collapsedTypography[lower].range) else { return nil }
        return collapsedTypography[lower]
    }

    func shiftEditingTypography(for edited: NSRange, delta: Int) {
        func shift(_ range: NSRange) -> NSRange? {
            if NSMaxRange(edited) <= range.location {
                return NSRange(location: range.location + delta, length: range.length)
            }
            return edited.location >= NSMaxRange(range) ? range : nil
        }
        func shiftBlock(_ block: EditingTypography.Block) -> EditingTypography.Block? {
            if let replacement = pendingExpandedCodeBlock, block.range == replacement.oldRange {
                return replacement.newBlock
            }
            if let code = block.codeBlock {
                if NSMaxRange(edited) <= block.range.location {
                    let shiftedCode = CodeBlockDescriptor(
                        range: NSRange(location: code.range.location + delta, length: code.range.length),
                        openingLine: NSRange(location: code.openingLine.location + delta, length: code.openingLine.length),
                        closingLine: NSRange(location: code.closingLine.location + delta, length: code.closingLine.length),
                        bodyRange: NSRange(location: code.bodyRange.location + delta, length: code.bodyRange.length),
                        language: code.language,
                        fenceChar: code.fenceChar,
                        fenceCount: code.fenceCount,
                        isFenced: code.isFenced,
                        isTopLevel: code.isTopLevel
                    )
                    return EditingTypography.Block(
                        range: shiftedCode.range,
                        hidden: [shiftedCode.openingLine, shiftedCode.closingLine],
                        properties: nil,
                        codeBlock: shiftedCode
                    )
                }
                if edited.location >= NSMaxRange(block.range) { return block }
                if edited.location >= code.bodyRange.location && NSMaxRange(edited) <= code.closingLine.location {
                    let newBodyLen = max(0, code.bodyRange.length + delta)
                    guard newBodyLen > 0 else { return nil }
                    let newBody = NSRange(location: code.bodyRange.location, length: newBodyLen)
                    let newClosing = NSRange(location: code.closingLine.location + delta, length: code.closingLine.length)
                    let newFull = NSUnionRange(code.openingLine, newClosing)
                    let shiftedCode = CodeBlockDescriptor(
                        range: newFull,
                        openingLine: code.openingLine,
                        closingLine: newClosing,
                        bodyRange: newBody,
                        language: code.language,
                        fenceChar: code.fenceChar,
                        fenceCount: code.fenceCount,
                        isFenced: code.isFenced,
                        isTopLevel: code.isTopLevel
                    )
                    return EditingTypography.Block(
                        range: newFull,
                        hidden: [code.openingLine, newClosing],
                        properties: nil,
                        codeBlock: shiftedCode
                    )
                }
                return nil
            }
            guard let range = shift(block.range) else { return nil }
            return EditingTypography.Block(range: range, hidden: block.hidden.compactMap(shift), properties: block.properties)
        }
        editingTypography.blocks = editingTypography.blocks.compactMap(shiftBlock)
        collapsedTypography = collapsedTypography.compactMap(shiftBlock)
        editingTypography.footnotes = Dictionary(uniqueKeysWithValues: editingTypography.footnotes.compactMap { key, value in
            shift(NSRange(location: key, length: value.length)).map { ($0.location, value) }
        })
    }

    func codeBodyEndOffset(for code: CodeBlockDescriptor, in text: NSString) -> Int {
        var end = code.closingLine.location
        if end > code.bodyRange.location && end <= text.length && text.character(at: end - 1) == 0x0A {
            end -= 1
            if end > code.bodyRange.location && text.character(at: end - 1) == 0x0D {
                end -= 1
            }
        }
        return max(code.bodyRange.location, end)
    }

    func enclosingCodeBlockBody(for selection: NSRange) -> CodeBlockDescriptor? {
        guard !isReading, isMarkdownDocument,
              let storage = textStorage, storage.length > 0 else { return nil }
        let candidates = collapsedTypography.compactMap(\.codeBlock) + (sourceStyling?.codeBlocks ?? [])
        for code in candidates where code.isFenced && code.bodyRange.length > 0 {
            if selection.length == 0 {
                if selection.location >= code.bodyRange.location && selection.location < code.closingLine.location {
                    return code
                }
            } else if selection.location >= code.bodyRange.location && NSMaxRange(selection) <= code.closingLine.location {
                return code
            }
        }
        return nil
    }

    func openCollapsedTypography(at event: NSEvent) -> Bool {
        guard !compositionActive, !collapsedTypography.isEmpty, event.clickCount == 1,
              event.modifierFlags.intersection([.shift, .command, .option, .control]).isEmpty else { return false }
        let point = convert(event.locationInWindow, from: nil)
        let local = CGPoint(x: point.x - textContainerInset.width, y: point.y - textContainerInset.height)
        guard local.x >= -10, local.x <= layoutContentWidth + 10,
              let manager = textLayoutManager, let content = manager.textContentManager else { return false }
        let hit = manager.textLayoutFragment(for: local) ?? manager.textLayoutFragment(for: CGPoint(x: 5, y: local.y))
        if let hit, let location = hit.textElement?.elementRange?.location {
            let offset = content.offset(from: content.documentRange.location, to: location)
            if let block = collapsedTypographyBlock(at: offset) {
                if block.properties != nil {
                    window?.makeFirstResponder(self)
                    setSelectedRange(NSRange(location: offset, length: 0))
                    return true
                }
                if let code = block.codeBlock, let storage = textStorage {
                    let insertion = characterIndexForInsertion(at: point)
                    let inHeaderStrip = (hit as? NoteLayoutFragment).map { frag in
                        frag.codeBlockCardStyle && frag.codeBlockHead
                            && local.y < frag.layoutFragmentFrame.minY + frag.codeBlockHeaderHeight + frag.blockPadding
                    } ?? false
                    if inHeaderStrip || NSLocationInRange(insertion, code.openingLine) {
                        window?.makeFirstResponder(self)
                        setSelectedRange(NSRange(location: code.bodyRange.location, length: 0))
                        return true
                    }
                    if NSLocationInRange(insertion, code.closingLine) {
                        let bodyEnd = codeBodyEndOffset(for: code, in: storage.string as NSString)
                        window?.makeFirstResponder(self)
                        setSelectedRange(NSRange(location: bodyEnd, length: 0))
                        return true
                    }
                    // 光标落点已在代码正文内，交由原生 mouseDown 保留双击选词、三击选行与拖选。
                    return false
                }
            }
        }
        // The properties fragment has no visible glyphs in the native text element.
        if let properties = collapsedTypography.first(where: { $0.properties != nil }),
           local.y >= 0, local.y < MacTypography.propertiesLineHeight(fontSize: bodyFontSize, bodyFont: bodyFontFamily) {
            window?.makeFirstResponder(self)
            setSelectedRange(NSRange(location: properties.range.location, length: 0))
            return true
        }
        return false
    }

    private func isCaretOnParagraphEdgeVisualLine(first: Bool) -> Bool {
        guard let manager = textLayoutManager, let content = manager.textContentManager,
              let storage = textStorage, storage.length > 0 else { return true }
        let caret = min(max(0, selectedRange().location), storage.length)
        let probe = caret == storage.length && storage.length > 0 ? storage.length - 1 : caret
        guard let loc = content.location(content.documentRange.location, offsetBy: probe),
              let fragment = manager.textLayoutFragment(for: loc) else { return true }
        let lines = fragment.textLineFragments
        guard lines.count > 1 else { return true }
        let fragStart = content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location)
        let localOffset = max(0, caret - fragStart)
        let targetLine = first ? lines.first! : lines.last!
        let r = targetLine.characterRange
        return localOffset >= r.location && localOffset <= NSMaxRange(r)
    }

    /// 非源码模式下上下键平滑进出折叠代码块、可视化表格、Frontmatter 与注释块。
    func enterHiddenTypographyLine(up: Bool) -> Bool {
        guard !compositionActive, isLivePreviewDocument, selectedRange().length == 0,
              let storage = textStorage, storage.length > 0 else { return false }
        guard isCaretOnParagraphEdgeVisualLine(first: up) else { return false }
        let text = storage.mutableString
        let caret = selectedRange().location
        let line = caret == storage.length && [0x0A, 0x0D].contains(text.character(at: storage.length - 1))
            ? NSRange(location: caret, length: 0)
            : text.lineRange(for: NSRange(location: caret, length: 0))

        // 1. 折叠围栏代码块：越过隐藏开/闭围栏行平滑进出正文首/末行，不展开围栏、不卡死。
        for block in collapsedTypography {
            guard let code = block.codeBlock else { continue }
            if !up {
                // 上方相邻行按 ↓ -> 进入代码正文首行
                if NSMaxRange(line) == code.openingLine.location {
                    let target = code.bodyRange.location
                    setSelectedRange(NSRange(location: target, length: 0))
                    scrollRangeToVisible(NSRange(location: target, length: 0))
                    return true
                }
                // 代码正文末行按 ↓ -> 越过隐藏闭围栏落到下方相邻行
                if NSMaxRange(line) == code.closingLine.location {
                    let afterClosing = NSMaxRange(code.closingLine)
                    let target: Int
                    if afterClosing < storage.length {
                        target = afterClosing
                    } else if afterClosing == storage.length,
                              storage.length > 0,
                              [0x0A, 0x0D].contains(text.character(at: storage.length - 1)) {
                        target = storage.length
                    } else {
                        target = codeBodyEndOffset(for: code, in: text)
                    }
                    setSelectedRange(NSRange(location: target, length: 0))
                    scrollRangeToVisible(NSRange(location: target, length: 0))
                    return true
                }
            } else {
                // 代码正文首行按 ↑ -> 越过隐藏开围栏落到上方相邻行
                if line.location == code.bodyRange.location {
                    let target: Int
                    if code.openingLine.location > 0 {
                        target = text.lineRange(for: NSRange(location: code.openingLine.location - 1, length: 0)).location
                    } else {
                        target = code.bodyRange.location
                    }
                    setSelectedRange(NSRange(location: target, length: 0))
                    scrollRangeToVisible(NSRange(location: target, length: 0))
                    return true
                }
                // 下方相邻行按 ↑ -> 进入代码正文末行
                if line.location == NSMaxRange(code.closingLine) {
                    let lastBodyAnchor = max(code.bodyRange.location, code.closingLine.location - 1)
                    let target = text.lineRange(for: NSRange(location: lastBodyAnchor, length: 0)).location
                    setSelectedRange(NSRange(location: target, length: 0))
                    scrollRangeToVisible(NSRange(location: target, length: 0))
                    return true
                }
            }
        }

        // 2. 可视化表格：上方相邻行按 ↓ 激活 (0, 0)；下方相邻行按 ↑ 激活末行首格 (lastRow, 0)。
        if isEditable {
            for (index, item) in mediaBlocks.enumerated()
            where !item.prepared.block.columns.isEmpty && index < mediaViews.count && mediaProjection.contains(item.range) {
                guard NSMaxRange(item.range) <= storage.length else { continue }
                let para = text.paragraphRange(for: item.range)
                if !up && NSMaxRange(line) == para.location {
                    tableEditor.beginEditing(mediaView: mediaViews[index], row: 0, column: 0)
                    return true
                }
                if up && line.location == NSMaxRange(para) {
                    let lastRow = max(0, Int(item.prepared.block.rows) - 1)
                    tableEditor.beginEditing(mediaView: mediaViews[index], row: lastRow, column: 0)
                    return true
                }
            }
        }

        // 3. Frontmatter / 注释折叠行仍按既有规则展开进入。
        guard !collapsedTypography.isEmpty else { return false }
        guard let hidden = collapsedTypography.lazy.filter({ !$0.isFencedCode }).flatMap(\.hidden).first(where: {
            up ? NSMaxRange($0) == line.location : $0.location == NSMaxRange(line)
        }) else { return false }
        let target = up ? text.lineRange(for: NSRange(location: NSMaxRange(hidden) - 1, length: 0)).location
            : hidden.location
        setSelectedRange(NSRange(location: target, length: 0))
        scrollRangeToVisible(NSRange(location: target, length: 0))
        return true
    }
}
