import AppKit
import CoreText
import HortusCore
import HortusApple

@MainActor
private final class MathCanvas: NSView {
    let prepared: PreparedMathBlock
    let bodySize: Double
    weak var owner: MathBlockView?
    override var isFlipped: Bool { true }
    init(_ prepared: PreparedMathBlock, size: Double) {
        self.prepared = prepared; bodySize = size
        super.init(frame: .zero)
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    override func draw(_ dirtyRect: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        let began = ProcessInfo.processInfo.systemUptime
        defer { owner?.recordDraw(since: began) }
        let foreground = NSColor.labelColor.usingColorSpace(.sRGB)!.cgColor
        if let math = prepared.math {
            MathRenderer.draw(math, in: context,
                origin: CGPoint(x: max(0, (bounds.width - math.size.width) / 2), y: MathTypography.padding),
                foreground: foreground, deviceScale: Double(window?.backingScaleFactor ?? 2))
        } else {
            NSColor.quaternaryLabelColor.withAlphaComponent(0.07).setFill()
            bounds.insetBy(dx: 0, dy: MathTypography.padding).fill()
            var lineY = 8.0
            if !prepared.reasonLines.isEmpty {
                context.setFillColor(NSColor.secondaryLabelColor.usingColorSpace(.sRGB)!.cgColor)
                for line in prepared.reasonLines {
                    context.saveGState()
                    context.translateBy(x: 8, y: lineY + 14)
                    context.scaleBy(x: 1, y: -1)
                    context.textMatrix = .identity; context.textPosition = .zero
                    CTLineDraw(line, context)
                    context.restoreGState()
                    lineY += 16
                }
            }
            context.setFillColor(foreground)
            for (index, line) in prepared.fallbackLines.enumerated() {
                context.saveGState()
                context.translateBy(x: 8, y: lineY + bodySize + Double(index) * (bodySize + 5))
                context.scaleBy(x: 1, y: -1)
                context.textMatrix = .identity; context.textPosition = .zero
                CTLineDraw(line, context)
                context.restoreGState()
            }
        }
    }
    override func accessibilityHitTest(_ point: NSPoint) -> Any? {
        let hit = MainActor.assumeIsolated { AccessibilityHitResult(value: cachedFormulaAccessibility(at: point)) }
        return hit.value ?? super.accessibilityHitTest(point)
    }
    override func mouseDown(with event: NSEvent) { owner?.handleMouseDown(event) }
    override func menu(for event: NSEvent) -> NSMenu? { owner?.menu(for: event) }
}

@MainActor
final class MathBlockView: NSView {
    var item: NoteMath
    private(set) var preferredSize: CGSize
    let scroll = FormulaScrollView()
    let bodySize: Double
    let reservedPrefixWidth: Double
    private(set) var scrollbarHeight: Double
    private let canvas: MathCanvas
    var containerPrefix: NSAttributedString?
    var quote = false
    var quoteHead = true
    var quoteTail = true
    var onSelect: (() -> Void)?
    var onDoubleClick: ((CGFloat?) -> Void)?
    private(set) var maximumDrawMilliseconds = 0.0
    override var isFlipped: Bool { true }
    init(_ item: NoteMath, width: Double, size: Double, prefixWidth: Double = 0, scrollerStyle: NSScroller.Style = NSScroller.preferredScrollerStyle) {
        self.item = item
        bodySize = size
        reservedPrefixWidth = prefixWidth
        canvas = MathCanvas(item.prepared, size: size)
        let availableWidth = max(80, width - prefixWidth)
        let wide = (item.prepared.math?.size.width ?? 0) > availableWidth
        scrollbarHeight = wide ? MathTypography.scrollbarHeight(style: scrollerStyle) : 0
        preferredSize = CGSize(width: width, height: (item.prepared.math.map { Double($0.size.height) } ?? item.prepared.fallbackHeight)
            + 2 * MathTypography.padding + scrollbarHeight)
        super.init(frame: CGRect(x: 0, y: 0, width: width + 12, height: preferredSize.height))
        canvas.owner = self
        toolTip = item.prepared.reason
        scroll.frame = CGRect(x: 12 + prefixWidth, y: 0, width: availableWidth, height: preferredSize.height)
        scroll.autoresizingMask = [.width, .height]
        scroll.drawsBackground = false; scroll.borderType = .noBorder
        scroll.contentView.drawsBackground = false
        scroll.scrollerStyle = scrollerStyle
        scroll.hasHorizontalScroller = wide; scroll.hasVerticalScroller = false
        scroll.verticalScrollElasticity = .none
        scroll.horizontalScrollElasticity = wide ? .automatic : .none
        scroll.autohidesScrollers = true
        canvas.frame = CGRect(x: 0, y: 0, width: max(availableWidth, item.prepared.math?.size.width ?? 0),
                              height: preferredSize.height - scrollbarHeight)
        scroll.documentView = canvas; addSubview(scroll)
        setAccessibilityElement(false); setAccessibilityRole(.image)
        setAccessibilityLabel(L10n.string("Formula: %@", item.prepared.block.latex))
        setAccessibilityHelp(item.prepared.reason)
    }
    required init?(coder: NSCoder) { nil }
    override func draw(_ dirtyRect: NSRect) {
        if quote {
            NSColor.secondaryLabelColor.withAlphaComponent(0.32).setFill()
            CGRect(x: 12, y: quoteHead ? 2 : 0, width: NoteLayoutFragment.quoteBarWidth,
                   height: max(0, bounds.height - (quoteHead ? 2 : 0) - (quoteTail ? 2 : 0))).fill()
        }
        let prefixX: CGFloat = 12 + (quote ? MacTypography.quoteIndent(fontSize: bodySize) : 0)
        containerPrefix?.draw(at: CGPoint(x: prefixX, y: max(0, (bounds.height - (containerPrefix?.size().height ?? 0)) / 2)))
    }
    func updateWidth(_ width: Double, scrollerStyle: NSScroller.Style) {
        let availableWidth = max(80, width - reservedPrefixWidth)
        let mathWidth = item.prepared.math?.size.width ?? 0
        let wide = mathWidth > availableWidth
        let nextScrollbar = wide ? MathTypography.scrollbarHeight(style: scrollerStyle) : 0
        let nextHeight = (item.prepared.math.map { Double($0.size.height) } ?? item.prepared.fallbackHeight)
            + 2 * MathTypography.padding + nextScrollbar
        let nextSize = CGSize(width: width, height: nextHeight)
        let changed = abs(preferredSize.width - nextSize.width) > 0.25
            || abs(preferredSize.height - nextSize.height) > 0.25
            || scrollbarHeight != nextScrollbar
        guard changed || scroll.scrollerStyle != scrollerStyle else { return }
        scrollbarHeight = nextScrollbar
        preferredSize = nextSize
        frame.size = CGSize(width: width + 12, height: nextSize.height)
        scroll.scrollerStyle = scrollerStyle
        scroll.hasHorizontalScroller = wide
        scroll.horizontalScrollElasticity = wide ? .automatic : .none
        scroll.frame = CGRect(x: 12 + reservedPrefixWidth, y: 0, width: availableWidth, height: nextSize.height)
        canvas.frame = CGRect(x: 0, y: 0, width: max(availableWidth, mathWidth), height: nextSize.height - nextScrollbar)
        needsDisplay = true
        canvas.needsDisplay = true
    }

    func redrawCanvas() {
        needsDisplay = true
        canvas.needsDisplay = true
    }
    override func accessibilityChildren() -> [Any]? { [] }
    override func accessibilityHitTest(_ point: NSPoint) -> Any? {
        let hit = MainActor.assumeIsolated { AccessibilityHitResult(value: cachedFormulaAccessibility(at: point)) }
        return hit.value ?? super.accessibilityHitTest(point)
    }
    fileprivate func handleMouseDown(_ event: NSEvent) {
        if DiagramTextView.isUnmodifiedDoubleClick(event), let onDoubleClick {
            let host = superview as? DiagramTextView
            let offset = (host != nil && host?.isEmbedded == false) ? host?.viewportOffsetForRect(frame) : nil
            onDoubleClick(offset)
            return
        }
        onSelect?()
    }
    override func mouseDown(with event: NSEvent) { handleMouseDown(event) }
    override func menu(for event: NSEvent) -> NSMenu? {
        onSelect?()
        let menu = NSMenu()
        let copy = NSMenuItem(title: L10n.string("Copy Markdown Source"), action: #selector(copySource(_:)), keyEquivalent: "")
        copy.target = self; menu.addItem(copy)
        return menu
    }
    @objc private func copySource(_ sender: Any?) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(item.prepared.source, forType: .string)
    }
    func recordDraw(since start: Double) {
        maximumDrawMilliseconds = max(maximumDrawMilliseconds, (ProcessInfo.processInfo.systemUptime - start) * 1000)
    }
    func capture() throws -> Data {
        guard let bitmap = canvas.bitmapImageRepForCachingDisplay(in: canvas.visibleRect) else { throw CocoaError(.fileWriteUnknown) }
        canvas.cacheDisplay(in: canvas.visibleRect, to: bitmap)
        guard let data = bitmap.representation(using: .png, properties: [:]) else { throw CocoaError(.fileWriteUnknown) }
        return data
    }
}

struct EditingMathBlock {
    var range: NSRange
    var paragraphRange: NSRange
    var tailStart: Int
    var item: NoteMath
    let visiblePrefix: String?
    let prefixWidth: Double
    let isQuote: Bool
}

extension DiagramTextView {
    private struct IndependentBlockMathPrefix {
        let isQuote: Bool
        let visiblePrefix: String?
        let prefixWidth: Double
    }

    private func parseIndependentBlockMathPrefix(for sourceRange: NSRange, in text: NSString, size: Double) -> IndependentBlockMathPrefix? {
        guard sourceRange.location >= 0, sourceRange.length >= 2, NSMaxRange(sourceRange) <= text.length else { return nil }
        let paragraph = text.paragraphRange(for: sourceRange)
        let afterLen = NSMaxRange(paragraph) - NSMaxRange(sourceRange)
        if afterLen > 0 {
            let after = text.substring(with: NSRange(location: NSMaxRange(sourceRange), length: afterLen))
            guard after.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        }
        let beforeLen = sourceRange.location - paragraph.location
        let before = beforeLen > 0 ? text.substring(with: NSRange(location: paragraph.location, length: beforeLen)) : ""
        let chars = Array(before.utf16)
        let count = chars.count
        var cursor = 0
        var isQuote = false
        while cursor < count {
            var p = cursor
            var spaces = 0
            while p < count && spaces < 3 && chars[p] == 0x20 { p += 1; spaces += 1 }
            if p < count && chars[p] == 0x3E { // '>'
                isQuote = true
                p += 1
                if p < count && chars[p] == 0x20 { p += 1 }
                cursor = p
            } else {
                break
            }
        }
        let indentStart = cursor
        while cursor < count && (chars[cursor] == 0x20 || chars[cursor] == 0x09) {
            cursor += 1
        }
        let leadingWhitespace = indentStart < cursor
            ? String(utf16CodeUnits: Array(chars[indentStart..<cursor]), count: cursor - indentStart)
            : ""
        let font = AppFonts.bodyFont(family: bodyFontFamily, size: size)
        let quoteIndentWidth = isQuote ? Double(MacTypography.quoteIndent(fontSize: size)) : 0
        if cursor == count {
            let indentWidth = leadingWhitespace.isEmpty
                ? 0
                : Double((leadingWhitespace as NSString).size(withAttributes: [.font: font]).width)
            return IndependentBlockMathPrefix(isQuote: isQuote, visiblePrefix: nil, prefixWidth: quoteIndentWidth + indentWidth)
        }
        let markerStart = cursor
        let ch = chars[markerStart]
        var visibleMarker: String?
        if ch == 0x2D || ch == 0x2A || ch == 0x2B { // '-', '*', '+'
            var s = markerStart + 1
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09) { s += 1 }
            guard s > markerStart + 1 else { return nil }
            if s + 2 < count && chars[s] == 0x5B
                && (chars[s + 1] == 0x20 || chars[s + 1] == 0x78 || chars[s + 1] == 0x58)
                && chars[s + 2] == 0x5D {
                let checked = chars[s + 1] != 0x20
                var t = s + 3
                while t < count && (chars[t] == 0x20 || chars[t] == 0x09) { t += 1 }
                guard t == count else { return nil }
                visibleMarker = (checked ? "☑ " : "☐ ")
            } else {
                guard s == count else { return nil }
                let depth = MacTypography.listNestingDepth(
                    in: text,
                    range: paragraph,
                    isReading: false,
                    styling: sourceStyling
                )
                let bullet = String(utf16CodeUnits: [MacTypography.unorderedBullet(forDepth: depth)], count: 1)
                visibleMarker = bullet + " "
            }
        } else if ch >= 0x30 && ch <= 0x39 {
            var d = markerStart
            while d < count && chars[d] >= 0x30 && chars[d] <= 0x39 && (d - markerStart) < 9 { d += 1 }
            guard d > markerStart, d < count, (chars[d] == 0x2E || chars[d] == 0x29) else { return nil }
            var s = d + 1
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09) { s += 1 }
            guard s > d + 1, s == count else { return nil }
            visibleMarker = String(utf16CodeUnits: Array(chars[markerStart..<count]), count: count - markerStart)
        } else {
            return nil
        }
        guard let visibleMarker else { return nil }
        let visible = leadingWhitespace + visibleMarker
        let visibleWidth = Double((visible as NSString).size(withAttributes: [.font: font]).width)
        return IndependentBlockMathPrefix(isQuote: isQuote, visiblePrefix: visible, prefixWidth: quoteIndentWidth + visibleWidth)
    }

    func independentBlockMathParagraphRanges(for prepared: [PreparedMathBlock]) -> [NSRange] {
        guard !isReading, let text: NSString = textStorage?.mutableString else { return [] }
        var result: [NSRange] = []
        for item in prepared where item.block.block {
            let sourceRange = NSRange(location: Int(item.block.sourceStart), length: Int(item.block.sourceLength))
            guard parseIndependentBlockMathPrefix(for: sourceRange, in: text, size: bodyFontSize) != nil else { continue }
            result.append(text.paragraphRange(for: sourceRange))
        }
        return result
    }

    func installEditingMath(_ prepared: [PreparedMathBlock], width: Double, size: Double) {
        guard !isReading, !compositionActive else { return }
        guard !prepared.isEmpty || !editingMathBlocks.isEmpty || !mathViews.isEmpty || !inlineMath.isEmpty else { return }
        guard let text: NSString = textStorage?.mutableString else { return }

        var blockOffsets: [UInt64: Int] = [:]
        var nextInline: [NoteMath] = []
        var nextBlocks: [EditingMathBlock] = []

        for item in prepared {
            let range = NSRange(location: Int(item.block.sourceStart), length: Int(item.block.sourceLength))
            guard range.location >= 0, range.length >= 2, NSMaxRange(range) <= text.length else { continue }
            let ordinal = blockOffsets[item.block.blockId, default: 0]
            blockOffsets[item.block.blockId] = ordinal + 1
            let noteMath = NoteMath(range: range, prepared: item, offset: ordinal)
            if item.block.block, let prefix = parseIndependentBlockMathPrefix(for: range, in: text, size: size) {
                let paragraphRange = text.paragraphRange(for: range)
                let lastChar = max(range.location, NSMaxRange(range) - 1)
                let tailStart = text.paragraphRange(for: NSRange(location: lastChar, length: 0)).location
                nextBlocks.append(EditingMathBlock(
                    range: range,
                    paragraphRange: paragraphRange,
                    tailStart: tailStart,
                    item: noteMath,
                    visiblePrefix: prefix.visiblePrefix,
                    prefixWidth: prefix.prefixWidth,
                    isQuote: prefix.isQuote
                ))
            } else {
                let raw = text.substring(with: range)
                if !raw.contains("\n") && !raw.contains("\r") {
                    nextInline.append(noteMath)
                }
            }
        }

        installInlineMath(nextInline, width: width, size: size)
        invalidateInlineMath()

        let oldBlocks = editingMathBlocks
        let oldExpanded = expandedMath
        let oldViews = mathViews
        let oldProjection = diagramStorage?.diagrams
        let nextExpanded = computeExpandedMath(for: nextBlocks)

        struct MathReuseKey: Hashable {
            let blockId: UInt64
            let latex: String
            let hasMath: Bool
            let reason: String?
            let size: Double
            let prefixBucket: Int
        }
        func makeMathReuseKey(blockId: UInt64, latex: String, hasMath: Bool, reason: String?, size: Double, prefixWidth: Double) -> MathReuseKey {
            MathReuseKey(
                blockId: blockId,
                latex: latex,
                hasMath: hasMath,
                reason: reason,
                size: size,
                prefixBucket: Int((prefixWidth * 4).rounded())
            )
        }
        var reuseBuckets: [MathReuseKey: [MathBlockView]] = [:]
        var consumedIDs = Set<ObjectIdentifier>()
        for view in oldViews {
            let k = makeMathReuseKey(
                blockId: view.item.prepared.block.blockId,
                latex: view.item.prepared.block.latex,
                hasMath: view.item.prepared.math != nil,
                reason: view.item.prepared.reason,
                size: view.bodySize,
                prefixWidth: view.reservedPrefixWidth
            )
            reuseBuckets[k, default: []].append(view)
        }
        let scrollerStyle = formulaScrollerStyle
        var changedRanges: [NSRange] = []

        let nextViews: [MathBlockView] = nextBlocks.map { block in
            let item = block.item
            let prefixWidth = block.prefixWidth
            let key = makeMathReuseKey(
                blockId: item.prepared.block.blockId,
                latex: item.prepared.block.latex,
                hasMath: item.prepared.math != nil,
                reason: item.prepared.reason,
                size: size,
                prefixWidth: prefixWidth
            )
            var reused: MathBlockView?
            if var bucket = reuseBuckets[key], !bucket.isEmpty {
                for idx in bucket.indices where abs(bucket[idx].reservedPrefixWidth - prefixWidth) < 0.25 {
                    let candidate = bucket.remove(at: idx)
                    reuseBuckets[key] = bucket
                    consumedIDs.insert(ObjectIdentifier(candidate))
                    reused = candidate
                    break
                }
            }
            let math = reused ?? MathBlockView(item, width: width, size: size, prefixWidth: prefixWidth, scrollerStyle: scrollerStyle)
            let oldPreferred = math.preferredSize
            math.item = item
            if reused != nil {
                math.updateWidth(width, scrollerStyle: scrollerStyle)
            }
            if reused == nil || math.item.range != item.range
                || abs(oldPreferred.height - math.preferredSize.height) > 0.25
                || abs(oldPreferred.width - math.preferredSize.width) > 0.25 {
                changedRanges.append(block.paragraphRange)
            }
            math.onDoubleClick = nil
            math.onSelect = { [weak self, weak math] in
                guard let self, let math, !self.compositionActive else { return }
                self.editingCoordinator?.userDidInteract()
                self.window?.makeFirstResponder(self)
                guard let current = self.editingMathBlocks.first(where: { $0.item.identity == math.item.identity }) else { return }
                if self.expandedMath.contains(current.item.identity) { return }
                let target = self.editingEntryLocation(for: current)
                self.setSelectedRange(NSRange(location: target, length: 0))
                self.editingCoordinator?.mediaSelectionChanged()
            }
            if math.superview !== self {
                math.isHidden = true
                addSubview(math)
            }
            return math
        }

        for removed in oldViews where !consumedIDs.contains(ObjectIdentifier(removed)) {
            removed.removeFromSuperview()
        }
        let nextIdentities = Set(nextBlocks.map(\.item.identity))
        for old in oldBlocks {
            if !nextIdentities.contains(old.item.identity) {
                changedRanges.append(old.paragraphRange)
            } else if oldExpanded.contains(old.item.identity) != nextExpanded.contains(old.item.identity) {
                changedRanges.append(old.paragraphRange)
            }
        }
        for block in nextBlocks {
            if oldExpanded.contains(block.item.identity) != nextExpanded.contains(block.item.identity) {
                changedRanges.append(block.paragraphRange)
            }
        }

        editingMathBlocks = nextBlocks
        expandedMath = nextExpanded
        mathViews = nextViews
        rebuildEditingMathParagraphs()
        updateProjectionRanges()

        let projectionChanged = diagramStorage?.diagrams != oldProjection
        if projectionChanged || !changedRanges.isEmpty {
            invalidateEditingMathRanges(changedRanges)
        }
        needsLayout = true
        needsDisplay = true
    }

    func computeExpandedMath(for blocks: [EditingMathBlock]) -> Set<MathIdentity> {
        guard !isReading, !blocks.isEmpty else { return [] }
        let selections = selectedRanges.map(\.rangeValue)
        let marked = compositionActive ? markedRange() : NSRange(location: NSNotFound, length: 0)
        let storage: NSString? = textStorage?.mutableString
        let textLength = storage?.length ?? sourceUTF16Length

        func touches(_ query: NSRange, _ paragraphRange: NSRange) -> Bool {
            guard query.location != NSNotFound, paragraphRange.length > 0 else { return false }
            if query.length == 0 {
                if NSLocationInRange(query.location, paragraphRange) { return true }
                if query.location == NSMaxRange(paragraphRange) && NSMaxRange(paragraphRange) == textLength,
                   let storage, NSMaxRange(paragraphRange) <= storage.length {
                    let last = storage.character(at: NSMaxRange(paragraphRange) - 1)
                    return last != 0x0A && last != 0x0D
                }
                return false
            }
            var effective = query
            if let storage, NSMaxRange(query) <= storage.length {
                let last = storage.character(at: NSMaxRange(query) - 1)
                if (last == 0x0A || last == 0x0D) && effective.length > 1 {
                    effective.length -= 1
                }
            }
            return NSIntersectionRange(effective, paragraphRange).length > 0
        }

        var result = Set<MathIdentity>()
        for block in blocks {
            if selections.contains(where: { touches($0, block.paragraphRange) }) || touches(marked, block.paragraphRange) {
                result.insert(block.item.identity)
            }
        }
        return result
    }

    func updateEditingMathProjection() {
        guard !isReading, !compositionActive, !editingMathBlocks.isEmpty else { return }
        let nextExpanded = computeExpandedMath(for: editingMathBlocks)
        guard nextExpanded != expandedMath else { return }
        let toggled = expandedMath.symmetricDifference(nextExpanded)
        let changedRanges = editingMathBlocks.filter { toggled.contains($0.item.identity) }.map(\.paragraphRange)
        expandedMath = nextExpanded
        rebuildEditingMathParagraphs()
        updateProjectionRanges()
        invalidateEditingMathRanges(changedRanges)
        needsLayout = true
        needsDisplay = true
    }

    func rebuildEditingMathParagraphs() {
        mathParagraphs.removeAll(keepingCapacity: true)
        for (index, block) in editingMathBlocks.enumerated() where index < mathViews.count {
            if !expandedMath.contains(block.item.identity) {
                mathParagraphs[block.paragraphRange.location] = mathViews[index]
            }
        }
    }

    func invalidateEditingMathRanges(_ ranges: [NSRange]) {
        guard let storage = textStorage, storage.length > 0 else { return }
        let clamped: [NSRange] = ranges.compactMap { raw in
            let start = min(max(0, raw.location), storage.length)
            let end = min(max(start, NSMaxRange(raw)), storage.length)
            return end > start ? NSRange(location: start, length: end - start) : nil
        }
        guard !clamped.isEmpty else { return }
        diagramStorage?.performEditingTransaction {
            for range in clamped {
                storage.edited(.editedAttributes, range: range, changeInLength: 0)
            }
        }
        if let manager = textLayoutManager, let content = manager.textContentManager,
           let minLocation = clamped.map(\.location).min(),
           let startLoc = content.location(content.documentRange.location, offsetBy: minLocation),
           let invalid = NSTextRange(location: startLoc, end: content.documentRange.endLocation) {
            manager.invalidateLayout(for: invalid)
        }
    }

    func editingEntryLocation(for block: EditingMathBlock) -> Int {
        guard let text: NSString = textStorage?.mutableString, NSMaxRange(block.range) <= text.length else {
            return min(sourceUTF16Length, block.range.location)
        }
        let maxInside = max(block.range.location, NSMaxRange(block.range) - 1)
        let newline = text.range(of: "\n", options: [], range: block.range)
        if newline.location != NSNotFound && newline.location + 1 < NSMaxRange(block.range) {
            var pos = newline.location + 1
            if block.isQuote {
                var p = pos
                var spaces = 0
                while p < NSMaxRange(block.range) && spaces < 3 && text.character(at: p) == 0x20 { p += 1; spaces += 1 }
                if p < NSMaxRange(block.range) && text.character(at: p) == 0x3E {
                    p += 1
                    if p < NSMaxRange(block.range) && text.character(at: p) == 0x20 { p += 1 }
                    pos = p
                }
            }
            return min(maxInside, pos)
        }
        return min(maxInside, block.range.location + min(2, block.range.length))
    }

    func collapsedEditingMathBlock(at offset: Int) -> EditingMathBlock? {
        guard !isReading else { return nil }
        return editingMathBlocks.first {
            !expandedMath.contains($0.item.identity) && $0.paragraphRange.location == offset
        }
    }

    func expandedEditingMathView(at tailOffset: Int) -> MathBlockView? {
        guard !isReading, !expandedMath.isEmpty else { return nil }
        guard let index = editingMathBlocks.firstIndex(where: {
            expandedMath.contains($0.item.identity) && $0.tailStart == tailOffset
        }), index < mathViews.count else { return nil }
        return mathViews[index]
    }

    func redrawMathViews() {
        for math in mathViews { math.redrawCanvas() }
    }

    func installMath(_ items: [NoteMath], width: Double, size: Double) {
        guard !items.isEmpty || !mathViews.isEmpty || !inlineMath.isEmpty else { return }
        let old = mathViews
        struct ReadingMathReuseKey: Hashable {
            let blockId: UInt64
            let latex: String
            let hasMath: Bool
            let reason: String?
            let size: Double
            let prefixBucket: Int
        }
        var reuseBuckets: [ReadingMathReuseKey: [MathBlockView]] = [:]
        var consumedIDs = Set<ObjectIdentifier>()
        for view in old {
            let k = ReadingMathReuseKey(
                blockId: view.item.prepared.block.blockId,
                latex: view.item.prepared.block.latex,
                hasMath: view.item.prepared.math != nil,
                reason: view.item.prepared.reason,
                size: view.bodySize,
                prefixBucket: Int((view.reservedPrefixWidth * 4).rounded())
            )
            reuseBuckets[k, default: []].append(view)
        }
        var changed: [NSRange] = []
        let scrollerStyle = formulaScrollerStyle
        let storage: NSString? = textStorage?.mutableString
        mathViews = items.filter { $0.prepared.block.block }.map { item in
            let prefixWidth: Double
            if let storage, item.range.location <= storage.length, item.range.length <= storage.length - item.range.location {
                let paragraph = storage.paragraphRange(for: item.range)
                let prefix = storage.substring(with: NSRange(location: paragraph.location, length: item.range.location - paragraph.location))
                if prefix.isEmpty {
                    prefixWidth = 0
                } else {
                    let prefixFont = AppFonts.bodyFont(family: bodyFontFamily, size: size)
                    prefixWidth = Double((prefix as NSString).size(withAttributes: [.font: prefixFont]).width)
                }
            } else {
                prefixWidth = 0
            }
            let key = ReadingMathReuseKey(
                blockId: item.prepared.block.blockId,
                latex: item.prepared.block.latex,
                hasMath: item.prepared.math != nil,
                reason: item.prepared.reason,
                size: size,
                prefixBucket: Int((prefixWidth * 4).rounded())
            )
            var reused: MathBlockView?
            if var bucket = reuseBuckets[key], !bucket.isEmpty {
                for idx in bucket.indices where abs(bucket[idx].reservedPrefixWidth - prefixWidth) < 0.25 {
                    let candidate = bucket.remove(at: idx)
                    reuseBuckets[key] = bucket
                    consumedIDs.insert(ObjectIdentifier(candidate))
                    reused = candidate
                    break
                }
            }
            let math = reused ?? MathBlockView(item, width: width, size: size, prefixWidth: prefixWidth, scrollerStyle: scrollerStyle)
            let oldPreferred = math.preferredSize
            math.item = item
            if reused != nil {
                math.updateWidth(width, scrollerStyle: scrollerStyle)
            }
            if reused == nil || math.item.range != item.range
                || abs(oldPreferred.height - math.preferredSize.height) > 0.25
                || abs(oldPreferred.width - math.preferredSize.width) > 0.25 {
                changed.append(item.range)
            }
            math.onSelect = { [weak self] in self?.setSelectedRange(item.range) }
            math.onDoubleClick = { [weak self, weak math] viewportOffset in
                guard let self, let math else { return }
                if self.isEmbedded {
                    self.onEmbeddedDoubleClick?()
                    return
                }
                _ = self.readingCoordinator?.requestEditingEntry(
                    sourceStart: Int(math.item.prepared.block.sourceStart),
                    selectionLength: 0,
                    viewportOffset: viewportOffset,
                    entryTarget: .sourceBlock
                )
            }
            if math.superview !== self { math.isHidden = true; addSubview(math) }
            return math
        }
        mathParagraphs.removeAll(keepingCapacity: true)
        if let storage {
            for math in mathViews { mathParagraphs[storage.paragraphRange(for: math.item.range).location] = math }
        }
        old.filter { !consumedIDs.contains(ObjectIdentifier($0)) }.forEach { $0.removeFromSuperview() }
        if let manager = textLayoutManager, let content = manager.textContentManager,
           let changedRange = changed.reduce(nil as NSRange?, { current, next in current.map { NSUnionRange($0, next) } ?? next }) {
            // 一次更新可能包含很多公式；合并失效范围，避免逐式重建原生元素缓存。
            let paragraph = storage?.paragraphRange(for: changedRange) ?? changedRange
            if let start = content.location(content.documentRange.location, offsetBy: paragraph.location),
               let end = content.location(start, offsetBy: paragraph.length),
               let range = NSTextRange(location: start, end: end) { manager.invalidateLayout(for: range) }
        }
        needsLayout = true
    }
    func mathView(at offset: Int) -> MathBlockView? {
        mathParagraphs[offset]
    }
}
