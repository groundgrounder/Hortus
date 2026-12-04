import AppKit
import HortusApple

struct EditingTypography: Equatable, Sendable {
    struct Block: Hashable, Sendable {
        let range: NSRange
        let hidden: [NSRange]
        let properties: String?
    }

    var blocks: [Block] = []
    var footnotes: [Int: Footnote] = [:]

    struct Footnote: Equatable, Sendable {
        let length: Int
        let display: String
    }

    nonisolated init() {}

    nonisolated init(text: String, runs: [SourceStyleRun], reading: ReadingViewModel?) {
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
        let mask: SourceStyleMask = [.fencedCode, .comment]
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
                let first = source.lineRange(for: NSRange(location: range.location, length: 0))
                let last = source.lineRange(for: NSRange(location: end - 1, length: 0))
                guard NSMaxRange(first) < last.location else { continue }
                let opening = source.substring(with: NSRange(location: range.location, length: NSMaxRange(first) - range.location))
                guard let fence = opening.first, fence == "`" || fence == "~" else { continue }
                let count = opening.prefix { $0 == fence }.count
                if opening.dropFirst(count).split(whereSeparator: \.isWhitespace).first == "mermaid" { continue }
                let tail = source.substring(with: last).trimmingCharacters(in: .whitespacesAndNewlines)
                // For container blocks the quote/list prefix can precede the closing fence.
                let closing = tail.drop(while: { $0 == ">" || $0 == " " || $0 == "\t" })
                guard closing.count >= count, closing.allSatisfy({ $0 == fence }) else { continue }
                let body = NSRange(location: NSMaxRange(first), length: last.location - NSMaxRange(first))
                guard !source.substring(with: body).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
                blocks.append(Block(range: NSUnionRange(first, last), hidden: [first, last], properties: nil))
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
            guard let range = shift(block.range) else { return nil }
            return EditingTypography.Block(range: range, hidden: block.hidden.compactMap(shift), properties: block.properties)
        }
        editingTypography.blocks = editingTypography.blocks.compactMap(shiftBlock)
        collapsedTypography = collapsedTypography.compactMap(shiftBlock)
        editingTypography.footnotes = Dictionary(uniqueKeysWithValues: editingTypography.footnotes.compactMap { key, value in
            shift(NSRange(location: key, length: value.length)).map { ($0.location, value) }
        })
    }

    func openCollapsedTypography(at event: NSEvent) -> Bool {
        guard !compositionActive, !collapsedTypography.isEmpty, event.clickCount == 1,
              event.modifierFlags.intersection([.shift, .command, .option, .control]).isEmpty else { return false }
        let point = convert(event.locationInWindow, from: nil)
        let local = CGPoint(x: point.x - textContainerInset.width, y: point.y - textContainerInset.height)
        guard local.x >= 0, local.x <= layoutContentWidth,
              let manager = textLayoutManager, let content = manager.textContentManager else { return false }
        let hit = manager.textLayoutFragment(for: local) ?? manager.textLayoutFragment(for: CGPoint(x: 5, y: local.y))
        if let hit, let location = hit.textElement?.elementRange?.location {
            let offset = content.offset(from: content.documentRange.location, to: location)
            if let block = collapsedTypographyBlock(at: offset), block.properties != nil || block.hidden.count == 2 {
                let insertion = characterIndexForInsertion(at: point)
                let target = block.properties != nil || !NSLocationInRange(insertion, block.range) ? offset : insertion
                window?.makeFirstResponder(self)
                setSelectedRange(NSRange(location: target, length: 0))
                return true
            }
        }
        // The properties fragment has no visible glyphs in the native text element.
        if let properties = collapsedTypography.first(where: { $0.properties != nil }),
           local.y >= 0, local.y < MacTypography.propertiesLineHeight(fontSize: bodyFontSize) {
            window?.makeFirstResponder(self)
            setSelectedRange(NSRange(location: properties.range.location, length: 0))
            return true
        }
        return false
    }

    // Native vertical movement skips zero-height elements. Select the adjoining source paragraph
    // when the next visual line would skip a folded properties or closing fence.
    func enterHiddenTypographyLine(up: Bool) -> Bool {
        guard !compositionActive, !collapsedTypography.isEmpty, selectedRange().length == 0,
              let storage = textStorage, storage.length > 0 else { return false }
        let caret = selectedRange().location
        let line = caret == storage.length && [0x0A, 0x0D].contains(storage.mutableString.character(at: storage.length - 1))
            ? NSRange(location: caret, length: 0)
            : storage.mutableString.lineRange(for: NSRange(location: caret, length: 0))
        guard let hidden = collapsedTypography.lazy.flatMap(\.hidden).first(where: {
            up ? NSMaxRange($0) == line.location : $0.location == NSMaxRange(line)
        }) else { return false }
        let target = up ? storage.mutableString.lineRange(for: NSRange(location: NSMaxRange(hidden) - 1, length: 0)).location
            : hidden.location
        setSelectedRange(NSRange(location: target, length: 0))
        scrollRangeToVisible(NSRange(location: target, length: 0))
        return true
    }
}
