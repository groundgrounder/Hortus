import AppKit
import CoreText

/// 附件只有一个 UTF-16 单元；原生 TextKit 2 负责换行、光标和整体选择。
@MainActor
final class InlineMathAttachment: NSTextAttachment {
    var item: NoteMath
    var availableWidth: Double
    let bodySize: Double
    let foreground: NSColor
    let naturalSize: CGSize
    let ascent: Double
    let descent: Double
    let bodyAscent: Double
    let scrollerStyle: NSScroller.Style
    let scrollbarHeight: Double
    private let layoutBounds: CGRect
    var maximumDrawMilliseconds = 0.0
    var wide: Bool { naturalSize.width > availableWidth }
    init(_ item: NoteMath, width: Double, size: Double, foreground: NSColor, scrollerStyle: NSScroller.Style = NSScroller.preferredScrollerStyle,
         bodyAscent: Double? = nil) {
        self.item = item; availableWidth = max(1, width); bodySize = size; self.foreground = foreground
        self.scrollerStyle = scrollerStyle
        if let math = item.prepared.math {
            naturalSize = math.size; ascent = math.ascent; descent = math.descent
        } else {
            var up: CGFloat = 0, down: CGFloat = 0
            let width = item.prepared.fallbackLines.first.map { CTLineGetTypographicBounds($0, &up, &down, nil) } ?? 0
            naturalSize = CGSize(width: width, height: up + down); ascent = Double(up); descent = Double(down)
        }
        scrollbarHeight = naturalSize.width > availableWidth ? MathTypography.scrollbarHeight(style: scrollerStyle) : 0
        // 小公式可使用现有的 4 pt 行间空白，不为不足一行的上伸重复增高行距。
        let resolvedBodyAscent = bodyAscent ?? Double(AppFonts.bodyFont(family: nil, size: MathTypography.bodySize(size, mask: item.prepared.block.mask)).ascender)
        self.bodyAscent = resolvedBodyAscent
        let layoutAscent = naturalSize.width <= availableWidth && ascent <= resolvedBodyAscent + 4 ? min(ascent, resolvedBodyAscent) : ascent
        layoutBounds = CGRect(x: 0, y: -descent - scrollbarHeight, width: min(naturalSize.width, availableWidth),
                              height: layoutAscent + descent + scrollbarHeight)
        super.init(data: nil, ofType: nil)
        allowsTextAttachmentView = false
        bounds = CGRect(x: 0, y: -descent - scrollbarHeight,
            width: min(naturalSize.width, availableWidth), height: naturalSize.height + scrollbarHeight)
        attachmentCell = InlineMathCell(size: layoutBounds.size, descent: descent + scrollbarHeight)
    }
    required init?(coder: NSCoder) { nil }
    override func attachmentBounds(for attributes: [NSAttributedString.Key: Any], location: any NSTextLocation,
                                   textContainer: NSTextContainer?, proposedLineFragment: CGRect, position: CGPoint) -> CGRect { layoutBounds }
    override func image(for bounds: CGRect, attributes: [NSAttributedString.Key: Any],
                        location: any NSTextLocation, textContainer: NSTextContainer?) -> NSImage? { nil }
}

/// 视图绘制矢量场景；原生附件格不再绘制缺失文件图标。
private final class InlineMathCell: NSTextAttachmentCell {
    let size: CGSize
    let descent: Double
    init(size: CGSize, descent: Double) {
        self.size = size; self.descent = descent
        super.init(textCell: "")
    }
    required init(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    override func cellSize() -> NSSize { size }
    override func cellBaselineOffset() -> NSPoint { NSPoint(x: 0, y: -descent) }
    override func draw(withFrame cellFrame: NSRect, in controlView: NSView?) {}
}

@MainActor
final class InlineMathView: NSView {
    let attachment: InlineMathAttachment
    lazy var scroll = FormulaScrollView()
    override var isFlipped: Bool { true }
    init(_ attachment: InlineMathAttachment) {
        self.attachment = attachment
        super.init(frame: CGRect(origin: .zero, size: attachment.bounds.size))
        let canvas = InlineMathCanvas(attachment)
        if attachment.wide {
            scroll.frame = bounds; scroll.autoresizingMask = [.width, .height]
            scroll.drawsBackground = false; scroll.contentView.drawsBackground = false
            scroll.borderType = .noBorder; scroll.hasHorizontalScroller = true
            scroll.scrollerStyle = attachment.scrollerStyle
            scroll.hasVerticalScroller = false; scroll.verticalScrollElasticity = .none
            scroll.autohidesScrollers = true
            scroll.documentView = canvas; addSubview(scroll)
        } else { addSubview(canvas) }
        toolTip = attachment.item.prepared.reason
        setAccessibilityElement(false); setAccessibilityRole(.image)
        setAccessibilityLabel(L10n.string("Formula: %@", attachment.item.prepared.block.latex))
        setAccessibilityHelp(attachment.item.prepared.reason)
    }
    required init?(coder: NSCoder) { nil }
    override func accessibilityChildren() -> [Any]? { [] }
    // 文字选择交给宿主；横向滚动仍由原生 scroll view 处理。
    override func hitTest(_ point: NSPoint) -> NSView? { attachment.wide ? super.hitTest(point) : nil }
    fileprivate func activateForEditingIfNeeded() -> Bool {
        var ancestor = superview
        while ancestor != nil && !(ancestor is DiagramTextView) { ancestor = ancestor?.superview }
        guard let host = ancestor as? DiagramTextView, !host.isReading, !host.compositionActive else { return false }
        host.editingCoordinator?.userDidInteract()
        host.window?.makeFirstResponder(host)
        let range = attachment.item.range
        let delimiter = attachment.item.prepared.block.block ? 2 : 1
        let target = min(host.sourceUTF16Length, min(NSMaxRange(range), range.location + min(delimiter, range.length)))
        host.setSelectedRange(NSRange(location: target, length: 0))
        host.editingCoordinator?.mediaSelectionChanged()
        return true
    }
    fileprivate func activateForReadingDoubleClickIfNeeded(_ event: NSEvent) -> Bool {
        guard DiagramTextView.isUnmodifiedDoubleClick(event) else { return false }
        var ancestor = superview
        while ancestor != nil && !(ancestor is DiagramTextView) { ancestor = ancestor?.superview }
        guard let host = ancestor as? DiagramTextView, host.isReading else { return false }
        if host.isEmbedded {
            host.onEmbeddedDoubleClick?()
            return host.onEmbeddedDoubleClick != nil
        }
        guard let coordinator = host.readingCoordinator else { return false }
        let pos = attachment.item.range.location
        let rectInHost = convert(bounds, to: host)
        let offset = host.viewportOffsetForCharacter(at: pos) ?? host.viewportOffsetForRect(rectInHost)
        return coordinator.requestEditingEntry(
            sourceStart: Int(attachment.item.prepared.block.sourceStart),
            selectionLength: 0,
            viewportOffset: offset,
            entryTarget: .prose
        )
    }
    override func mouseDown(with event: NSEvent) {
        if activateForEditingIfNeeded() { return }
        if activateForReadingDoubleClickIfNeeded(event) { return }
        super.mouseDown(with: event)
    }
}

@MainActor
private final class InlineMathCanvas: NSView {
    let attachment: InlineMathAttachment
    override var isFlipped: Bool { true }
    init(_ attachment: InlineMathAttachment) {
        self.attachment = attachment
        super.init(frame: CGRect(origin: .zero, size: attachment.naturalSize))
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    override func mouseDown(with event: NSEvent) {
        var ancestor = superview
        while ancestor != nil && !(ancestor is InlineMathView) { ancestor = ancestor?.superview }
        if let owner = ancestor as? InlineMathView {
            if owner.activateForEditingIfNeeded() { return }
            if owner.activateForReadingDoubleClickIfNeeded(event) { return }
        }
        super.mouseDown(with: event)
    }
    override func draw(_ dirtyRect: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        let began = ProcessInfo.processInfo.systemUptime
        defer { attachment.maximumDrawMilliseconds = max(attachment.maximumDrawMilliseconds, (ProcessInfo.processInfo.systemUptime - began) * 1000) }
        var ancestor = superview
        while ancestor != nil && !(ancestor is DiagramTextView) { ancestor = ancestor?.superview }
        let host = ancestor as? DiagramTextView
        let selected = host?.selectedRanges.contains {
            NSIntersectionRange($0.rangeValue, attachment.item.range).length > 0
        } ?? false
        // 原生选区已覆盖整行，透明画布跟随正文的活动/非活动高亮。
        if !selected && attachment.item.prepared.math == nil {
            NSColor.quaternaryLabelColor.withAlphaComponent(0.10).setFill(); bounds.fill()
        }
        let active = host?.window?.isKeyWindow == true && host?.window?.firstResponder === host
        let selectedColor = active ? NSColor.selectedTextColor : NSColor.unemphasizedSelectedTextColor
        let foreground = (selected ? selectedColor : attachment.foreground).usingColorSpace(.sRGB)!.cgColor
        if let math = attachment.item.prepared.math {
            MathRenderer.draw(math, in: context, origin: .zero, foreground: foreground,
                deviceScale: Double(window?.backingScaleFactor ?? 2))
        } else if let line = attachment.item.prepared.fallbackLines.first {
            context.saveGState()
            context.setFillColor(foreground)
            context.translateBy(x: 0, y: attachment.ascent); context.scaleBy(x: 1, y: -1)
            context.textMatrix = .identity; context.textPosition = .zero
            CTLineDraw(line, context); context.restoreGState()
        }
    }
}

extension DiagramTextView {
    func installInlineMath(_ items: [NoteMath], width: Double, size: Double, replacing: NSRange? = nil) {
        let previous = inlineMath
        let retained = Dictionary(previous.values.map { ($0.item.identity, $0) }, uniquingKeysWith: { first, _ in first })
        var next: [Int: InlineMathAttachment] = [:]
        var removed = retained
        var changed: [NSRange] = []
        let scrollerStyle = formulaScrollerStyle
        let scrollbarHeight = MathTypography.scrollbarHeight(style: scrollerStyle)
        var ascents: [Double: Double] = [:]
        for item in items {
            let color = sourceStyling?.style(item.prepared.block.mask)[.foregroundColor] as? NSColor ?? .textColor
            let fontSize = MathTypography.bodySize(size, mask: item.prepared.block.mask)
            let expectedAscent = ascents[fontSize] ?? Double(AppFonts.bodyFont(family: bodyFontFamily, size: fontSize).ascender)
            ascents[fontSize] = expectedAscent
            if let old = retained[item.identity], old.item.prepared.source == item.prepared.source,
               old.item.prepared.block.mask == item.prepared.block.mask,
               (old.item.prepared.math != nil) == (item.prepared.math != nil),
               old.item.prepared.reason == item.prepared.reason,
               old.bodySize == size,
               abs(old.bodyAscent - expectedAscent) <= 0.01,
               old.foreground == color,
               old.scrollbarHeight == (old.wide ? scrollbarHeight : 0),
               (old.availableWidth == width
                || (!old.wide && (old.item.prepared.math?.size.width ?? 0) + 2 * MathTypography.padding <= min(old.availableWidth, width))) {
                removed.removeValue(forKey: item.identity)
                let moved = old.item.range != item.range
                if moved && !isReading {
                    changed.append(old.item.range)
                    changed.append(item.range)
                }
                old.availableWidth = width
                old.item = item; next[item.range.location] = old
            } else {
                next[item.range.location] = InlineMathAttachment(item, width: width, size: size, foreground: color,
                    scrollerStyle: scrollerStyle, bodyAscent: expectedAscent)
                changed.append(item.range)
            }
        }
        for old in removed.values {
            guard let replacing else { changed.append(old.item.range); continue }
            let range = old.item.range
            if range.location < replacing.location {
                changed.append(NSRange(location: range.location, length: min(NSMaxRange(range), replacing.location) - range.location))
            }
            if NSMaxRange(range) > NSMaxRange(replacing) {
                let start = max(range.location, NSMaxRange(replacing))
                changed.append(NSRange(location: start, length: NSMaxRange(range) - start))
            }
        }
        // 新表必须在文本存储编辑前可见，原生段落回调随时可能请求附件。
        inlineMath = next
        sortedInlineMathLocations = next.keys.sorted()
        inlineMathInvalidation = changed.reduce(nil as NSRange?) { current, range in current.map { NSUnionRange($0, range) } ?? range }
    }

    /// 返回完整落入指定非活动段落内的编辑态行内公式附件（按起点升序，O(log F + k)）。
    func editingInlineMathAttachments(in paragraphRange: NSRange) -> [InlineMathAttachment] {
        guard !isReading, !sortedInlineMathLocations.isEmpty, paragraphRange.length >= 2 else { return [] }
        let paraStart = paragraphRange.location
        var paraContentEnd = NSMaxRange(paragraphRange)
        if let raw = textStorage?.string as NSString?, paraContentEnd <= raw.length {
            while paraContentEnd > paraStart {
                let unit = raw.character(at: paraContentEnd - 1)
                if unit == 0x0A || unit == 0x0D { paraContentEnd -= 1 } else { break }
            }
        }
        guard paraContentEnd - paraStart >= 2 else { return [] }
        var low = 0, high = sortedInlineMathLocations.count
        while low < high {
            let mid = (low + high) / 2
            if sortedInlineMathLocations[mid] < paraStart { low = mid + 1 } else { high = mid }
        }
        var result: [InlineMathAttachment] = []
        var index = low
        while index < sortedInlineMathLocations.count {
            let loc = sortedInlineMathLocations[index]
            if loc >= paraContentEnd { break }
            if let attachment = inlineMath[loc] {
                let r = attachment.item.range
                if r.length >= 2 && r.location >= paraStart && NSMaxRange(r) <= paraContentEnd {
                    result.append(attachment)
                }
            }
            index += 1
        }
        return result
    }

    /// 将非活动段落内的行内公式投影为严格等长 UTF-16：首字符 `\u{FFFC}` 挂附件，其余 `L-1` 个 `\u{2060}` 透明隐藏。
    func projectEditingInlineMath(
        into source: NSAttributedString,
        range: NSRange,
        attachments: [InlineMathAttachment]? = nil
    ) -> NSAttributedString {
        let resolved = attachments ?? editingInlineMathAttachments(in: range)
        guard !resolved.isEmpty, source.length > 0 else { return source }
        let projected = NSMutableAttributedString(attributedString: source)
        for attachment in resolved {
            let r = attachment.item.range
            let localStart = r.location - range.location
            let localLength = r.length
            guard localStart >= 0, localLength >= 2, localStart + localLength <= projected.length else { continue }
            let headRange = NSRange(location: localStart, length: 1)
            projected.replaceCharacters(in: headRange, with: "\u{FFFC}")
            projected.addAttribute(.attachment, value: attachment, range: headRange)
            projected.removeAttribute(.backgroundColor, range: headRange)
            projected.removeAttribute(.strikethroughStyle, range: headRange)
            projected.removeAttribute(.underlineStyle, range: headRange)

            let tailRange = NSRange(location: localStart + 1, length: localLength - 1)
            projected.replaceCharacters(in: tailRange, with: String(repeating: "\u{2060}", count: tailRange.length))
            projected.addAttribute(.foregroundColor, value: NSColor.clear, range: tailRange)
            projected.removeAttribute(.backgroundColor, range: tailRange)
            projected.removeAttribute(.strikethroughStyle, range: tailRange)
            projected.removeAttribute(.underlineStyle, range: tailRange)
            projected.removeAttribute(.attachment, range: tailRange)
        }
        assert(projected.length == source.length, "编辑态行内公式投影必须保持严格等长 UTF-16")
        return projected
    }

    func invalidateInlineMath() {
        guard let storage = textStorage, let range = inlineMathInvalidation else { return }
        let start = min(range.location, storage.length), end = min(NSMaxRange(range), storage.length)
        if end > start {
            diagramStorage?.performEditingTransaction {
                storage.edited(.editedAttributes, range: NSRange(location: start, length: end - start), changeInLength: 0)
            }
        }
    }

    func selectionPlainText() -> String? {
        guard let storage = textStorage else { return nil }
        let items = (inlineMath.values.map { $0.item } + mathViews.map { $0.item }).sorted { $0.range.location > $1.range.location }
        let pieces = selectedRanges.compactMap { value -> String? in
            let range = value.rangeValue
            guard range.length > 0, NSMaxRange(range) <= storage.length else { return nil }
            let result = NSMutableString(string: (storage.string as NSString).substring(with: range))
            for item in items {
                // 仅对完整落入选区且存储中确为单字符 `\u{FFFC}` 占位符的公式执行源码还原；
                // 空公式（如 `$$ $$`）本身已按多字符源码显示，部分选中时直接保留原文子串。
                guard item.range.length == 1,
                      item.range.location >= range.location,
                      NSMaxRange(item.range) <= NSMaxRange(range) else { continue }
                let local = NSRange(location: item.range.location - range.location, length: item.range.length)
                guard local.location >= 0, NSMaxRange(local) <= result.length,
                      result.character(at: local.location) == 0xFFFC else { continue }
                result.replaceCharacters(in: local, with: item.prepared.block.displaySource)
            }
            return result as String
        }
        return pieces.isEmpty ? nil : pieces.joined(separator: "\n")
    }
}
