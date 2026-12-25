import AppKit

/// 保留原始文本与位置；仅在显示元素中使用等长的不可见字符，避免排版隐藏源码。
final class DiagramContentStorage: NSTextContentStorage, @preconcurrency NSTextContentStorageDelegate {
    weak var editor: DiagramTextView?
    var diagrams: [NSRange] = [] {
        didSet {
            if oldValue != diagrams {
                projections = [:]
                mergedDiagrams = Self.mergeSorted(diagrams)
            }
        }
    }
    var inlineMedia: [NSRange] = [] {
        didSet {
            if oldValue != inlineMedia {
                projections = [:]
                sortedInlineMedia = inlineMedia.filter { $0.length > 0 }.sorted { $0.location < $1.location }
            }
        }
    }
    private var mergedDiagrams: [NSRange] = []
    private var sortedInlineMedia: [NSRange] = []
    private var projections: [NSRange: NSTextParagraph] = [:]
    override init() { super.init(); delegate = self }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private static func mergeSorted(_ ranges: [NSRange]) -> [NSRange] {
        let nonEmpty = ranges.filter { $0.length > 0 }
        guard nonEmpty.count > 1 else { return nonEmpty }
        let sorted = nonEmpty.sorted {
            $0.location != $1.location ? $0.location < $1.location : $0.length < $1.length
        }
        var merged: [NSRange] = []
        merged.reserveCapacity(sorted.count)
        for range in sorted {
            if let last = merged.last, range.location <= NSMaxRange(last) {
                let end = max(NSMaxRange(last), NSMaxRange(range))
                merged[merged.count - 1] = NSRange(location: last.location, length: end - last.location)
            } else {
                merged.append(range)
            }
        }
        return merged
    }

    private func diagramContaining(_ location: Int) -> NSRange? {
        guard !mergedDiagrams.isEmpty else { return nil }
        var low = 0, high = mergedDiagrams.count
        while low < high {
            let mid = (low + high) / 2
            if NSMaxRange(mergedDiagrams[mid]) <= location {
                low = mid + 1
            } else {
                high = mid
            }
        }
        guard low < mergedDiagrams.count, NSLocationInRange(location, mergedDiagrams[low]) else { return nil }
        return mergedDiagrams[low]
    }

    private func overlappingInlineMedia(for range: NSRange) -> [NSRange] {
        guard !sortedInlineMedia.isEmpty, range.length > 0 else { return [] }
        var low = 0, high = sortedInlineMedia.count
        while low < high {
            let mid = (low + high) / 2
            if NSMaxRange(sortedInlineMedia[mid]) <= range.location {
                low = mid + 1
            } else {
                high = mid
            }
        }
        let rangeEnd = NSMaxRange(range)
        var result: [NSRange] = []
        var idx = low
        while idx < sortedInlineMedia.count && sortedInlineMedia[idx].location < rangeEnd {
            let inter = NSIntersectionRange(sortedInlineMedia[idx], range)
            if inter.length > 0 {
                result.append(inter)
            }
            idx += 1
        }
        return result
    }

    @MainActor
    func textContentStorage(_ storage: NSTextContentStorage, textParagraphWith range: NSRange) -> NSTextParagraph? {
        guard diagramContaining(range.location) != nil else {
            guard let view = editor, let styling = view.sourceStyling, let storage = textStorage,
                  NSMaxRange(range) <= storage.length else { return nil }
            if view.isPlainTextDocument {
                let plain = styling.plainTextParagraph(storage.attributedSubstring(from: range), range: range, in: view)
                return NSTextParagraph(attributedString: plain)
            }
            guard !styling.runs.isEmpty else { return nil }
            let documentText: NSString = storage.mutableString
            let dark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            let increasedContrast = view.increasedContrast
            let styled = styling.paragraph(storage.attributedSubstring(from: range), range: range, in: view)
            let useLivePreview = view.shouldUseLivePreview(for: range)
            let inlineMathAttachments = useLivePreview ? view.editingInlineMathAttachments(in: range) : []
            let inlineMathRanges = inlineMathAttachments.map(\.item.range)
            let live = useLivePreview
                ? LivePreviewProjection.project(
                    styled,
                    range: range,
                    styling: styling,
                    fontSize: view.bodyFontSize,
                    documentText: documentText,
                    skipInlineRanges: inlineMathRanges,
                    footnotes: view.editingTypography.footnotes,
                    dark: dark,
                    increasedContrast: increasedContrast
                )
                : styled
            let withMath = useLivePreview && !inlineMathAttachments.isEmpty
                ? view.projectEditingInlineMath(into: live, range: range, attachments: inlineMathAttachments)
                : live
            let laidOut = MacTypography.applyParagraphLayout(
                to: withMath,
                range: range,
                styling: styling,
                isReading: view.isReading,
                isMmd: view.isMermaidDocument,
                fontSize: view.bodyFontSize,
                availableWidth: view.layoutContentWidth,
                documentText: documentText,
                isLivePreview: useLivePreview,
                sourceMode: view.sourceMode,
                dark: dark,
                increasedContrast: increasedContrast
            )
            let hidden = overlappingInlineMedia(for: range)
            guard !hidden.isEmpty else { return NSTextParagraph(attributedString: laidOut) }
            let projected = NSMutableAttributedString(attributedString: laidOut)
            for item in hidden {
                let local = NSRange(location: item.location - range.location, length: item.length)
                projected.replaceCharacters(in: local, with: String(repeating: "\u{2060}", count: local.length))
                projected.setAttributes([.font: NSFont.systemFont(ofSize: 1)], range: local)
            }
            return NSTextParagraph(attributedString: projected)
        }
        if let paragraph = projections[range] { return paragraph }
        let paragraph = NSTextParagraph(attributedString: NSAttributedString(string: String(repeating: "\u{2060}", count: max(0, range.length - 1)) + "\n",
                                                                            attributes: [.font: NSFont.systemFont(ofSize: 1)]))
        projections[range] = paragraph
        return paragraph
    }

    /// 枚举直接越过图内源码；反向枚举仍返回图块首段，边界覆盖被跳过的范围。
    override func enumerateTextElements(from location: (any NSTextLocation)?, options: NSTextContentManager.EnumerationOptions = [],
                                        using block: (NSTextElement) -> Bool) -> (any NSTextLocation)? {
        guard !mergedDiagrams.isEmpty else { return super.enumerateTextElements(from: location, options: options, using: block) }
        let reverse = options.contains(.reverse)
        var position = location ?? (reverse ? documentRange.endLocation : documentRange.location)
        var edge: (any NSTextLocation)?
        while true {
            var next: (any NSTextLocation)?
            var stopped = false
            let currentEdge = super.enumerateTextElements(from: position, options: options) { element in
                guard let range = element.elementRange else { return block(element) }
                let offset = self.offset(from: self.documentRange.location, to: range.location)
                if let diagram = self.diagramContaining(offset), offset > diagram.location {
                    let target: Int
                    if reverse, let text: NSString = self.textStorage?.mutableString {
                        target = NSMaxRange(text.paragraphRange(for: NSRange(location: diagram.location, length: 0)))
                    } else { target = NSMaxRange(diagram) }
                    next = self.location(self.documentRange.location, offsetBy: target)
                    return false
                }
                if !block(element) { stopped = true; return false }
                return true
            }
            if let currentEdge { edge = currentEdge }
            if stopped || next == nil { return edge }
            // 原生组合或跨围栏替换可能暂时使范围落在段落中间，不能在同一位置反复枚举。
            let direction = next!.compare(position)
            if direction != (reverse ? .orderedAscending : .orderedDescending) { return edge }
            position = next!
            edge = position
        }
    }
}
