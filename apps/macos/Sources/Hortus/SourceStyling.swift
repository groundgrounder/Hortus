import AppKit
import CoreText
import HortusCore
import HortusApple

/// macOS 端排版节奏与列表悬挂缩进（仅收口于 macOS 层，不改 apps/apple）。
enum MacTypography {
    private static let wordJoiner: UTF16.CodeUnit = 0x2060
    private static let bullet: UTF16.CodeUnit = 0x2022
    private static let hollowBullet: UTF16.CodeUnit = 0x25E6
    private static let squareBullet: UTF16.CodeUnit = 0x25AA
    private static let uncheckedBox: UTF16.CodeUnit = 0x2610
    private static let checkedBox: UTF16.CodeUnit = 0x2611
    private static let maxListBlockLookbackLines = 256

    /// 标题字号倍率：H1 1.80×（27 pt）、H2 1.35×（~20 pt）、H3 1.18×（~18 pt）、H4–H6 1.0×。
    static func headingScale(level: Int) -> Double {
        switch level {
        case 1: return 1.80
        case 2: return 1.35
        case 3: return 1.18
        default: return 1.0
        }
    }

    /// 正文与列表行距：按字号自适应，15 pt 时 7 pt（约 1.55–1.6× 视觉行高）。
    static func bodyLineSpacing(fontSize: Double) -> CGFloat {
        max(4, (fontSize * 0.46).rounded())
    }

    /// 代码块内部略紧凑行距：15 pt 时 5 pt。
    static func codeBlockLineSpacing(fontSize: Double) -> CGFloat {
        max(3, (fontSize * 0.30).rounded())
    }

    /// 标题多行折行行距：与各级标题字号协调。
    static func headingLineSpacing(level: Int, fontSize: Double) -> CGFloat {
        let headingSize = fontSize * headingScale(level: level)
        return max(5, (headingSize * 0.30).rounded())
    }

    /// Newsprint 风格标题段前/段后章节留白：以 15 pt 为基线按字号比例缩放。
    static func headingSpacing(level: Int, fontSize: Double) -> (before: CGFloat, after: CGFloat) {
        let scale = fontSize / 15.0
        switch level {
        case 1: return ((24 * scale).rounded(), (18 * scale).rounded())
        case 2: return ((30 * scale).rounded(), (10 * scale).rounded())
        case 3: return ((24 * scale).rounded(), (8 * scale).rounded())
        default: return ((18 * scale).rounded(), (6 * scale).rounded())
        }
    }

    static func bodyParagraphSpacing(fontSize: Double) -> CGFloat {
        max(2, 4 * fontSize / 15)
    }

    static func listParagraphSpacing(fontSize: Double) -> CGFloat {
        5 * fontSize / 15
    }

    static func codeBlockPadding(fontSize: Double) -> CGFloat {
        (5 * fontSize / 15).rounded()
    }

    static func codeBlockHeaderHeight(fontSize: Double) -> CGFloat {
        (26 * fontSize / 15).rounded()
    }

    static func codeBlockCardPadding(fontSize: Double) -> CGFloat {
        (8 * fontSize / 15).rounded()
    }

    static func codeBlockAdjacentGap(fontSize: Double) -> CGFloat {
        (8 * fontSize / 15).rounded()
    }

    static func propertiesLineHeight(fontSize: Double, bodyFont: String? = nil) -> CGFloat {
        let font = AppFonts.bodyFont(family: bodyFont, size: fontSize)
        return ceil(font.ascender - font.descender + font.leading) + codeBlockPadding(fontSize: fontSize)
    }

    static func calloutTitleAttributes(
        fontSize: Double,
        bodyFont: String? = nil,
        kind: CalloutKind = .note,
        dark: Bool = false,
        increasedContrast: Bool = false
    ) -> [NSAttributedString.Key: Any] {
        _ = (dark, increasedContrast)
        return [
            .font: AppFonts.bodyFont(family: bodyFont, size: fontSize, weight: .semibold),
            .foregroundColor: CalloutTheme.dynamicTitleColor(for: kind),
            .calloutTitleKind: kind.rawValue,
        ]
    }

    /// 列表统一块级左缩进（15 pt 时 17 pt），相对正文形成清晰块级层次。
    static func baseListIndent(fontSize: Double) -> CGFloat {
        (fontSize * 1.15).rounded()
    }

    /// 嵌套列表每级缩进台阶（15 pt 时 22 pt，对标 Newsprint ~1.5em）。
    static func listIndentStep(fontSize: Double) -> CGFloat {
        (fontSize * 1.45).rounded()
    }

    /// 无序列表按嵌套深度循环呈现符号（严格 1 个 UTF-16 code unit）：• → ◦ → ▪ → •。
    static func unorderedBullet(forDepth depth: Int) -> UTF16.CodeUnit {
        switch max(0, depth) % 3 {
        case 1: return hollowBullet
        case 2: return squareBullet
        default: return bullet
        }
    }

    /// 引用块与 Callout 段落文字左缩进（15 pt 时 16 pt）。
    static func quoteIndent(fontSize: Double) -> CGFloat {
        max(12, (16.0 * fontSize / 15.0).rounded())
    }

    static func paragraphStyle(for mask: UInt32, fontSize: Double) -> NSMutableParagraphStyle {
        let styleMask = SourceStyleMask(rawValue: mask)
        let heading = styleMask.headingLevel
        let isCodeBlock = styleMask.containsAny(.codeOrFenced)
        let isFrontmatter = styleMask.contains(.frontmatter)
        let isRule = styleMask.contains(.rule)
        let paragraph = NSMutableParagraphStyle()
        if heading > 0 {
            paragraph.lineSpacing = headingLineSpacing(level: heading, fontSize: fontSize)
            let spacing = headingSpacing(level: heading, fontSize: fontSize)
            paragraph.paragraphSpacingBefore = spacing.before
            paragraph.paragraphSpacing = spacing.after
        } else if isCodeBlock {
            paragraph.lineSpacing = codeBlockLineSpacing(fontSize: fontSize)
            paragraph.paragraphSpacingBefore = 0
            paragraph.paragraphSpacing = 0
        } else if isFrontmatter || isRule {
            paragraph.lineSpacing = bodyLineSpacing(fontSize: fontSize)
            paragraph.paragraphSpacingBefore = 0
            paragraph.paragraphSpacing = 0
        } else {
            paragraph.lineSpacing = bodyLineSpacing(fontSize: fontSize)
            paragraph.paragraphSpacingBefore = 0
            paragraph.paragraphSpacing = bodyParagraphSpacing(fontSize: fontSize)
        }
        return paragraph
    }

    private struct ParsedListBlockLine {
        let isBlank: Bool
        let isList: Bool
        let quoteDepth: Int
        let column: Int
    }

    private struct ListPrefixInfo {
        let leadingStart: Int
        let markerIndex: Int
        let prefixEnd: Int
        let isUnorderedBullet: Bool
    }

    /// 解析文档中单行的引用层数、引用后的前导视觉列宽以及是否为列表项（零堆分配）。
    @MainActor
    private static func parseListBlockLine(
        in documentText: NSString,
        lineRange: NSRange,
        isReading: Bool,
        styling: SourceStyling?
    ) -> ParsedListBlockLine {
        var contentEnd = NSMaxRange(lineRange)
        while contentEnd > lineRange.location {
            let unit = documentText.character(at: contentEnd - 1)
            if unit == 0x0A || unit == 0x0D {
                contentEnd -= 1
            } else {
                break
            }
        }

        var cursor = lineRange.location
        var quoteDepth = 0
        if !isReading {
            while cursor < contentEnd {
                while cursor < contentEnd && documentText.character(at: cursor) == wordJoiner {
                    cursor += 1
                }
                var p = cursor
                var spaces = 0
                while p < contentEnd && spaces < 3 && documentText.character(at: p) == 0x20 {
                    p += 1
                    spaces += 1
                }
                if p < contentEnd && documentText.character(at: p) == 0x3E { // '>'
                    quoteDepth += 1
                    p += 1
                    if p < contentEnd && documentText.character(at: p) == 0x20 {
                        p += 1
                    }
                    cursor = p
                } else {
                    break
                }
            }
        }

        var column = 0
        while cursor < contentEnd {
            let ch = documentText.character(at: cursor)
            if ch == 0x20 {
                column += 1
                cursor += 1
            } else if ch == 0x09 {
                column = ((column / 4) + 1) * 4
                cursor += 1
            } else if ch == wordJoiner {
                cursor += 1
            } else {
                break
            }
        }

        if cursor >= contentEnd {
            if isReading, let styling, contentEnd > lineRange.location {
                var mask: UInt32 = 0
                styling.overlapping(NSRange(location: lineRange.location, length: contentEnd - lineRange.location)) { run, _ in
                    mask |= run.mask
                }
                if (mask & (64 | 4096)) != 0 { quoteDepth = 1 }
            }
            return ParsedListBlockLine(isBlank: true, isList: false, quoteDepth: quoteDepth, column: column)
        }

        if let styling {
            var lineMask: UInt32 = 0
            styling.overlapping(NSRange(location: lineRange.location, length: contentEnd - lineRange.location)) { run, _ in
                lineMask |= run.mask
            }
            if isReading && (lineMask & (64 | 4096)) != 0 {
                quoteDepth = 1
            }
            if (lineMask & (32 | 65536 | 16384 | 32768)) != 0 {
                return ParsedListBlockLine(isBlank: false, isList: false, quoteDepth: quoteDepth, column: column)
            }
        }

        let ch = documentText.character(at: cursor)
        let isList: Bool
        if isReading {
            if ch == bullet || ch == hollowBullet || ch == squareBullet || ch == uncheckedBox || ch == checkedBox {
                var s = cursor + 1
                while s < contentEnd && documentText.character(at: s) == wordJoiner { s += 1 }
                isList = s == contentEnd || documentText.character(at: s) == 0x20 || documentText.character(at: s) == 0x09
            } else if ch >= 0x30 && ch <= 0x39 {
                var d = cursor
                while d < contentEnd && (d - cursor) < 9 {
                    let u = documentText.character(at: d)
                    if u >= 0x30 && u <= 0x39 { d += 1 } else { break }
                }
                if d > cursor && d < contentEnd {
                    let delim = documentText.character(at: d)
                    if delim == 0x2E || delim == 0x29 {
                        var s = d + 1
                        while s < contentEnd && documentText.character(at: s) == wordJoiner { s += 1 }
                        isList = s < contentEnd && (documentText.character(at: s) == 0x20 || documentText.character(at: s) == 0x09)
                    } else {
                        isList = false
                    }
                } else {
                    isList = false
                }
            } else {
                isList = false
            }
        } else {
            if ch == 0x2D || ch == 0x2A || ch == 0x2B { // '-', '*', '+'
                let next = cursor + 1
                if next < contentEnd && (documentText.character(at: next) == 0x20 || documentText.character(at: next) == 0x09) {
                    // 排除 `- - -` / `* * *` 等水平分隔线误判为列表项。
                    if ch == 0x2D || ch == 0x2A {
                        var sameCount = 1
                        var onlyRuleChars = true
                        var probe = next
                        while probe < contentEnd {
                            let u = documentText.character(at: probe)
                            if u == ch {
                                sameCount += 1
                            } else if u != 0x20 && u != 0x09 {
                                onlyRuleChars = false
                                break
                            }
                            probe += 1
                        }
                        isList = !(onlyRuleChars && sameCount >= 3)
                    } else {
                        isList = true
                    }
                } else {
                    isList = false
                }
            } else if ch >= 0x30 && ch <= 0x39 {
                var d = cursor
                while d < contentEnd && (d - cursor) < 9 {
                    let u = documentText.character(at: d)
                    if u >= 0x30 && u <= 0x39 { d += 1 } else { break }
                }
                if d > cursor && d < contentEnd {
                    let delim = documentText.character(at: d)
                    if (delim == 0x2E || delim == 0x29) && d + 1 < contentEnd {
                        let after = documentText.character(at: d + 1)
                        isList = after == 0x20 || after == 0x09
                    } else {
                        isList = false
                    }
                } else {
                    isList = false
                }
            } else {
                isList = false
            }
        }

        return ParsedListBlockLine(isBlank: false, isList: isList, quoteDepth: quoteDepth, column: column)
    }

    /// 通过相邻列表块单调缩进栈计算当前列表项的嵌套层级（0 为顶层）。
    /// 统一兼容 2 空格、4 空格、Tab 及阅读态压缩前导缩进，回溯上限 256 行保证长文 O(1) 性能。
    @MainActor
    static func listNestingDepth(
        in documentText: NSString,
        range: NSRange,
        isReading: Bool,
        styling: SourceStyling? = nil
    ) -> Int {
        let docLength = documentText.length
        guard docLength > 0, range.location != NSNotFound, range.location >= 0, range.location < docLength else {
            return 0
        }
        let currentLineRange = documentText.lineRange(for: NSRange(location: range.location, length: 0))
        let current = parseListBlockLine(in: documentText, lineRange: currentLineRange, isReading: isReading, styling: styling)
        guard current.isList else { return 0 }

        let targetQuoteDepth = current.quoteDepth
        var reversedColumns: [Int] = [current.column]
        reversedColumns.reserveCapacity(16)

        var cursor = currentLineRange.location
        var consecutiveBlanks = 0
        var scannedLines = 0
        while cursor > 0 && scannedLines < maxListBlockLookbackLines {
            let prevLineRange = documentText.lineRange(for: NSRange(location: cursor - 1, length: 0))
            guard prevLineRange.location < cursor else { break }
            cursor = prevLineRange.location
            scannedLines += 1

            let parsed = parseListBlockLine(in: documentText, lineRange: prevLineRange, isReading: isReading, styling: styling)
            if parsed.isBlank {
                if !isReading && parsed.quoteDepth != targetQuoteDepth {
                    break
                }
                consecutiveBlanks += 1
                if consecutiveBlanks >= 2 { break }
                continue
            }
            if !parsed.isList || parsed.quoteDepth != targetQuoteDepth {
                break
            }
            consecutiveBlanks = 0
            reversedColumns.append(parsed.column)
        }

        var stack: [Int] = []
        stack.reserveCapacity(8)
        if let firstColumn = reversedColumns.last, firstColumn >= 2 {
            stack.append(0)
        }
        for column in reversedColumns.reversed() {
            while let top = stack.last, top >= column {
                stack.removeLast()
            }
            stack.append(column)
        }
        return max(0, stack.count - 1)
    }

    /// 编辑态修改某行缩进或删改父列表项后，定位紧随其后受影响的同一连续列表块范围用于局部属性失效。
    @MainActor
    static func followingListBlockRange(
        in documentText: NSString,
        after editedRange: NSRange,
        styling: SourceStyling? = nil,
        includeEditedStartLine: Bool = false
    ) -> NSRange? {
        let docLength = documentText.length
        guard docLength > 0, editedRange.location != NSNotFound else { return nil }
        let clampedStart = min(max(0, editedRange.location), docLength)
        let clampedEnd = min(max(clampedStart, NSMaxRange(editedRange)), docLength)

        let scanStart: Int
        if includeEditedStartLine && clampedStart < docLength {
            scanStart = documentText.lineRange(for: NSRange(location: clampedStart, length: 0)).location
        } else if clampedEnd > clampedStart {
            var queryLength = clampedEnd - clampedStart
            let lastUnit = documentText.character(at: clampedEnd - 1)
            if lastUnit == 0x0A || lastUnit == 0x0D {
                queryLength -= 1
            }
            let coveredLines = documentText.lineRange(for: NSRange(location: clampedStart, length: max(0, queryLength)))
            scanStart = NSMaxRange(coveredLines)
        } else if clampedStart < docLength {
            let coveredLines = documentText.lineRange(for: NSRange(location: clampedStart, length: 0))
            scanStart = NSMaxRange(coveredLines)
        } else {
            return nil
        }

        guard scanStart < docLength else { return nil }
        var cursor = scanStart
        var consecutiveBlanks = 0
        var scannedLines = 0
        var listStart: Int?
        var listEnd = scanStart

        while cursor < docLength && scannedLines < maxListBlockLookbackLines {
            let lineRange = documentText.lineRange(for: NSRange(location: cursor, length: 0))
            guard NSMaxRange(lineRange) > cursor else { break }
            scannedLines += 1

            let parsed = parseListBlockLine(in: documentText, lineRange: lineRange, isReading: false, styling: styling)
            if parsed.isBlank {
                consecutiveBlanks += 1
                if consecutiveBlanks >= 2 { break }
                cursor = NSMaxRange(lineRange)
                continue
            }
            if !parsed.isList {
                break
            }
            consecutiveBlanks = 0
            if listStart == nil { listStart = lineRange.location }
            listEnd = NSMaxRange(lineRange)
            cursor = NSMaxRange(lineRange)
        }

        guard let start = listStart, listEnd > start else { return nil }
        return NSRange(location: start, length: listEnd - start)
    }

    /// 为最终显示段落补齐列表分级缩进、无序层级符号（阅读态等长替换）、悬挂对齐、任务复选框矢量展示、Callout 标题图标留白以及空行段距收口。
    @MainActor
    static func applyParagraphLayout(
        to source: NSAttributedString,
        range: NSRange,
        styling: SourceStyling,
        isReading: Bool,
        isMmd: Bool,
        fontSize: Double,
        availableWidth: CGFloat,
        documentText: NSString? = nil,
        isLivePreview: Bool = true,
        sourceMode: Bool = false,
        dark: Bool = false,
        increasedContrast: Bool = false
    ) -> NSAttributedString {
        guard !isMmd, source.length > 0 else { return source }
        let raw = source.string as NSString
        var contentLength = source.length
        while contentLength > 0 {
            let ch = raw.character(at: contentLength - 1)
            if ch == 0x0A || ch == 0x0D {
                contentLength -= 1
            } else {
                break
            }
        }

        if contentLength == 0 {
            let updated = NSMutableAttributedString(attributedString: source)
            if sourceMode {
                let emptyFont = AppFonts.codeFont(family: styling.codeFontFamily, size: fontSize)
                updated.addAttributes([
                    .font: emptyFont,
                    .paragraphStyle: PlainTextStyling.paragraphStyle(fontSize: fontSize),
                ], range: NSRange(location: 0, length: updated.length))
            } else {
                let emptyFont = AppFonts.bodyFont(family: styling.bodyFontFamily, size: fontSize)
                updated.addAttributes([.font: emptyFont, .paragraphStyle: NSParagraphStyle.default],
                                      range: NSRange(location: 0, length: updated.length))
            }
            return updated
        }
        if sourceMode {
            return source
        }

        var paragraphMask: UInt32 = 0
        let contentDocRange = NSRange(location: range.location, length: contentLength)
        styling.overlapping(contentDocRange) { run, _ in
            paragraphMask |= run.mask
        }
        let isFirstParagraph = range.location == 0
        let styleMask = SourceStyleMask(rawValue: paragraphMask)
        let headingLevel = styleMask.headingLevel
        let calloutDescriptor = sourceMode ? nil : (styling.calloutDescriptor(at: range.location) ?? styling.calloutDescriptor(overlapping: contentDocRange))
        let inCallout = calloutDescriptor != nil || (!sourceMode && styleMask.contains(.callout))
        let isQuote = styleMask.containsAny(.quoteOrCallout) || inCallout
        let quoteLeftIndent = isQuote ? quoteIndent(fontSize: fontSize) : 0
        let calloutTailIndent: CGFloat = inCallout ? -12 : 0
        if !styleMask.containsAny([.codeBlock, .frontmatter, .callout]),
           !inCallout,
           raw.character(at: 0) == 0x2060 || isQuote,
           let documentText, NSMaxRange(range) <= documentText.length {
            let rawLine = documentText.substring(with: range)
            if MacTextUtilities.isEmptyQuoteLine(rawLine) {
                let updated = NSMutableAttributedString(attributedString: source)
                let emptyFont = AppFonts.bodyFont(family: styling.bodyFontFamily, size: fontSize)
                updated.addAttributes([.font: emptyFont, .paragraphStyle: NSParagraphStyle.default],
                                      range: NSRange(location: 0, length: updated.length))
                return updated
            }
        }

        // 标题段落：文首（offset == 0）段前距归零；引用内标题同步应用引用左缩进。
        if headingLevel > 0 {
            let baseStyle = (source.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
                ?? paragraphStyle(for: paragraphMask, fontSize: fontSize)
            let needsZeroBefore = isFirstParagraph && baseStyle.paragraphSpacingBefore > 0
            if !needsZeroBefore && !isQuote { return source }
            let updated = NSMutableAttributedString(attributedString: source)
            let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
            if needsZeroBefore { mutable.paragraphSpacingBefore = 0 }
            if isQuote {
                mutable.firstLineHeadIndent = quoteLeftIndent
                mutable.headIndent = quoteLeftIndent
                if calloutTailIndent < 0 { mutable.tailIndent = calloutTailIndent }
            }
            updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
            return updated
        }

        // 代码块、Frontmatter、水平分隔线不套用列表悬挂缩进；
        // 位于引用或 Callout 内的代码块按引用内容区左缩进，避开 3 pt 竖条并留出卡片内边距。
        if styleMask.containsAny(.blockCodeOrMeta) {
            if styleMask.contains(.codeBlock) && isQuote {
                let baseStyle = (source.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
                    ?? paragraphStyle(for: paragraphMask, fontSize: fontSize)
                let isFencedCard = isReading && (styleMask.contains(.fencedCode)
                    || styling.codeBlock(overlapping: range)?.isFenced == true)
                let indent = isFencedCard ? quoteLeftIndent + 10 : quoteLeftIndent
                let updated = NSMutableAttributedString(attributedString: source)
                let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
                mutable.firstLineHeadIndent = indent
                mutable.headIndent = indent
                if isFencedCard {
                    mutable.tailIndent = inCallout ? -20 : -10
                } else if calloutTailIndent < 0 {
                    mutable.tailIndent = calloutTailIndent
                }
                updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
                return updated
            }
            if styleMask.contains(.codeBlock) && styling.flushCodeBlockCards && isReading {
                let isFencedCard = styleMask.contains(.fencedCode)
                    || styling.codeBlock(overlapping: range)?.isFenced == true
                let indent: CGFloat = isFencedCard ? 10 : 6
                let baseStyle = (source.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
                    ?? paragraphStyle(for: paragraphMask, fontSize: fontSize)
                let updated = NSMutableAttributedString(attributedString: source)
                let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
                mutable.firstLineHeadIndent = indent
                mutable.headIndent = indent
                mutable.tailIndent = -indent
                updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
                return updated
            }
            return source
        }

        var chars = [UTF16.CodeUnit](repeating: 0, count: contentLength)
        raw.getCharacters(&chars, range: NSRange(location: 0, length: contentLength))

        var masks: [UInt32] = []
        if !isReading {
            masks = [UInt32](repeating: 0, count: contentLength)
            styling.overlapping(contentDocRange) { run, intersection in
                let localStart = intersection.location - range.location
                let localEnd = localStart + intersection.length
                for index in localStart..<localEnd {
                    masks[index] = run.mask
                }
            }
        }

        let baseStyle = (source.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
            ?? paragraphStyle(for: 0, fontSize: fontSize)

        if let info = listPrefixInfo(chars: chars, masks: masks, isReading: isReading) {
            let depth: Int
            if let documentText {
                depth = listNestingDepth(in: documentText, range: range, isReading: isReading, styling: styling)
            } else {
                depth = listNestingDepth(in: raw, range: NSRange(location: 0, length: source.length), isReading: isReading, styling: nil)
            }

            let updated = NSMutableAttributedString(attributedString: source)
            if isReading && info.isUnorderedBullet && depth > 0 && chars[info.markerIndex] == bullet {
                let desiredBullet = unorderedBullet(forDepth: depth)
                if desiredBullet != bullet {
                    updated.replaceCharacters(
                        in: NSRange(location: info.markerIndex, length: 1),
                        with: String(utf16CodeUnits: [desiredBullet], count: 1)
                    )
                }
            }

            // 阅读态与编辑态非活动行任务列表：隐藏原生锯齿 `☐`/`☑`，标记矢量圆角框绘制，并对已完成任务正文轻度柔化。
            let markerUnit = chars[info.markerIndex]
            if (isReading || isLivePreview) && !sourceMode && (markerUnit == uncheckedBox || markerUnit == checkedBox) {
                let isChecked = markerUnit == checkedBox
                let boxRange = NSRange(location: info.markerIndex, length: 1)
                updated.addAttribute(.foregroundColor, value: NSColor.clear, range: boxRange)
                updated.addAttribute(.vectorTaskCheckbox, value: isChecked, range: boxRange)
                if isChecked && info.prefixEnd < contentLength {
                    let completedColor = TaskCheckboxTheme.dynamicCompletedTextColor
                    let bodyRange = NSRange(location: info.prefixEnd, length: contentLength - info.prefixEnd)
                    updated.enumerateAttributes(in: bodyRange, options: []) { attrs, subrange, _ in
                        if let fg = attrs[.foregroundColor] as? NSColor, fg == NSColor.clear {
                            return
                        }
                        if let rawMask = attrs[.sourceStyle] as? UInt32 {
                            let m = SourceStyleMask(rawValue: rawMask)
                            if m.containsAny([.link, .wiki, .tag]) {
                                return
                            }
                        }
                        updated.addAttribute(.foregroundColor, value: completedColor, range: subrange)
                    }
                }
            }

            let blockIndent = quoteLeftIndent + baseListIndent(fontSize: fontSize)
            let maxIndent = max(blockIndent, availableWidth * 0.45)
            let targetMarkerX = min(blockIndent + CGFloat(depth) * listIndentStep(fontSize: fontSize), maxIndent)
            let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()

            var tabCount = 0
            var lastTabIndex = -1
            if info.leadingStart < info.markerIndex {
                for index in info.leadingStart..<info.markerIndex where chars[index] == 0x09 {
                    tabCount += 1
                    lastTabIndex = index
                }
            }

            let firstLineHeadIndent: CGFloat
            if tabCount > 0 {
                firstLineHeadIndent = blockIndent
                let prefixBeforeLeadingWidth = measureVisibleRangeWidth(
                    updated,
                    range: 0..<info.leadingStart,
                    paragraphStyle: baseStyle,
                    startingX: 0
                )
                let trailingSpaceWidth = measureVisibleRangeWidth(
                    updated,
                    range: (lastTabIndex + 1)..<info.markerIndex,
                    paragraphStyle: baseStyle,
                    startingX: 0
                )
                let minStartX = firstLineHeadIndent + prefixBeforeLeadingWidth
                let endOfTabsX = targetMarkerX - trailingSpaceWidth
                if endOfTabsX > minStartX + 0.5 {
                    let delta = endOfTabsX - minStartX
                    mutable.tabStops = (1...tabCount).map { step in
                        NSTextTab(textAlignment: .left, location: minStartX + delta * CGFloat(step) / CGFloat(tabCount))
                    }
                    mutable.defaultTabInterval = baseStyle.defaultTabInterval > 0 ? baseStyle.defaultTabInterval : 28
                }
            } else {
                let leadingWhitespaceWidth = measureVisibleRangeWidth(
                    updated,
                    range: info.leadingStart..<info.markerIndex,
                    paragraphStyle: baseStyle,
                    startingX: 0
                )
                firstLineHeadIndent = max(blockIndent, targetMarkerX - leadingWhitespaceWidth)
            }

            let measuredEnd = measureVisiblePrefixWidth(
                updated,
                prefixLength: info.prefixEnd,
                paragraphStyle: mutable,
                startingX: firstLineHeadIndent
            )
            let headIndent = min(measuredEnd, maxIndent)

            mutable.firstLineHeadIndent = firstLineHeadIndent
            mutable.headIndent = headIndent
            if calloutTailIndent < 0 { mutable.tailIndent = calloutTailIndent }
            if isFirstParagraph { mutable.paragraphSpacingBefore = 0 }
            mutable.paragraphSpacing = listParagraphSpacing(fontSize: fontSize)
            updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
            assert(updated.length == source.length, "列表排版布局必须保持严格等长 UTF-16")
            return updated
        }

        if isQuote {
            var isCalloutTitleLine = inCallout && !sourceMode && (
                calloutDescriptor.map { NSIntersectionRange(range, $0.titleLine).length > 0 } ?? false
            )
            if !isCalloutTitleLine && inCallout && !sourceMode && (isReading || isLivePreview) {
                source.enumerateAttribute(.calloutTitleKind, in: NSRange(location: 0, length: contentLength), options: []) { value, _, stop in
                    if value != nil {
                        isCalloutTitleLine = true
                        stop.pointee = true
                    }
                }
            }
            let effectiveLeftIndent = isCalloutTitleLine
                ? quoteLeftIndent + CalloutTheme.titleIconReservedWidth(fontSize: fontSize)
                : quoteLeftIndent
            let updated = NSMutableAttributedString(attributedString: source)
            let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
            mutable.firstLineHeadIndent = effectiveLeftIndent
            mutable.headIndent = effectiveLeftIndent
            if calloutTailIndent < 0 { mutable.tailIndent = calloutTailIndent }
            if isFirstParagraph { mutable.paragraphSpacingBefore = 0 }
            updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
            return updated
        }

        if isFirstParagraph && baseStyle.paragraphSpacingBefore > 0 {
            let updated = NSMutableAttributedString(attributedString: source)
            let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
            mutable.paragraphSpacingBefore = 0
            updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
            return updated
        }

        return source
    }

    private static func listPrefixInfo(chars: [UTF16.CodeUnit], masks: [UInt32], isReading: Bool) -> ListPrefixInfo? {
        let count = chars.count
        guard count > 0 else { return nil }

        func isSourceMarker(_ index: Int) -> Bool {
            guard !isReading, index < masks.count else { return true }
            let mask = masks[index]
            return (mask & 1) != 0 && (mask & (32 | 65536 | 2048 | 16384 | 32768 | 16 | 256)) == 0
        }

        var cursor = 0
        // 编辑态支持引用块内嵌套列表（如 `> - item`）；非活动行 `> ` 已被投影为 `\u{2060}`，直接跳过。
        if !isReading {
            while cursor < count {
                while cursor < count && chars[cursor] == wordJoiner { cursor += 1 }
                var p = cursor
                var spaces = 0
                while p < count && spaces < 3 && chars[p] == 0x20 && isSourceMarker(p) {
                    p += 1
                    spaces += 1
                }
                if p < count && chars[p] == 0x3E && isSourceMarker(p) { // '>'
                    p += 1
                    if p < count && chars[p] == 0x20 && isSourceMarker(p) { p += 1 }
                    cursor = p
                } else {
                    break
                }
            }
        }

        let leadingStart = cursor
        // 前导缩进（空格、Tab 与已被隐藏的零宽字符）。
        while cursor < count && (chars[cursor] == 0x20 || chars[cursor] == 0x09 || chars[cursor] == wordJoiner) {
            cursor += 1
        }
        guard cursor < count else { return nil }
        let m = cursor
        let ch = chars[m]

        // 1. 阅读态或编辑态非活动行的无序列表符号 `•` / `◦` / `▪`
        if ch == bullet || ch == hollowBullet || ch == squareBullet {
            guard isReading || isSourceMarker(m) else { return nil }
            var s = m + 1
            while s < count && chars[s] == wordJoiner { s += 1 }
            let spaceStart = s
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09 || chars[s] == wordJoiner) { s += 1 }
            guard s > spaceStart || s == count else { return nil }
            return ListPrefixInfo(leadingStart: leadingStart, markerIndex: m, prefixEnd: s, isUnorderedBullet: true)
        }

        // 2. 阅读态或编辑态非活动行的任务复选框 `☐` / `☑`
        if ch == uncheckedBox || ch == checkedBox {
            guard isReading || isSourceMarker(m) else { return nil }
            var s = m + 1
            while s < count && chars[s] == wordJoiner { s += 1 }
            let spaceStart = s
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09 || chars[s] == wordJoiner) { s += 1 }
            guard s > spaceStart || s == count else { return nil }
            return ListPrefixInfo(leadingStart: leadingStart, markerIndex: m, prefixEnd: s, isUnorderedBullet: false)
        }

        // 3. 编辑态活动行无序列表与任务列表：`- ` / `* ` / `+ ` 及 `- [ ] ` / `- [x] `
        if !isReading && (ch == 0x2D || ch == 0x2A || ch == 0x2B) && isSourceMarker(m) {
            var s = m + 1
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09) { s += 1 }
            guard s > m + 1 else { return nil }
            if s + 2 < count
                && chars[s] == 0x5B // '['
                && (chars[s + 1] == 0x20 || chars[s + 1] == 0x78 || chars[s + 1] == 0x58)
                && chars[s + 2] == 0x5D // ']'
                && isSourceMarker(s) && isSourceMarker(s + 1) && isSourceMarker(s + 2)
                && (s + 3 == count || chars[s + 3] == 0x20 || chars[s + 3] == 0x09) {
                var t = s + 3
                while t < count && (chars[t] == 0x20 || chars[t] == 0x09) { t += 1 }
                return ListPrefixInfo(leadingStart: leadingStart, markerIndex: m, prefixEnd: t, isUnorderedBullet: false)
            }
            return ListPrefixInfo(leadingStart: leadingStart, markerIndex: m, prefixEnd: s, isUnorderedBullet: false)
        }

        // 4. 有序列表（阅读态与编辑态统一）：`1. ` / `10. ` / `1) `
        if ch >= 0x30 && ch <= 0x39 {
            var d = m
            while d < count && chars[d] >= 0x30 && chars[d] <= 0x39 && (d - m) < 9 && (isReading || isSourceMarker(d)) {
                d += 1
            }
            guard d > m, d < count, (chars[d] == 0x2E || chars[d] == 0x29), (isReading || isSourceMarker(d)) else {
                return nil
            }
            var s = d + 1
            while s < count && chars[s] == wordJoiner { s += 1 }
            let spaceStart = s
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09 || chars[s] == wordJoiner) { s += 1 }
            guard s > spaceStart else { return nil }
            return ListPrefixInfo(leadingStart: leadingStart, markerIndex: m, prefixEnd: s, isUnorderedBullet: false)
        }

        return nil
    }

    /// 精确测量列表可见前缀终点 X：从 `startingX` 起步，忽略 `\u{2060}` 零宽隐藏字符，保留尾随空格宽度并按段落 Tab 位推进。
    static func measureVisiblePrefixWidth(
        _ attributed: NSAttributedString,
        prefixLength: Int,
        paragraphStyle: NSParagraphStyle,
        startingX: CGFloat = 0
    ) -> CGFloat {
        guard prefixLength > 0, prefixLength <= attributed.length else { return startingX }
        return measureVisibleRangeWidth(
            attributed,
            range: 0..<prefixLength,
            paragraphStyle: paragraphStyle,
            startingX: startingX
        )
    }

    private static func measureVisibleRangeWidth(
        _ attributed: NSAttributedString,
        range: Range<Int>,
        paragraphStyle: NSParagraphStyle,
        startingX: CGFloat
    ) -> CGFloat {
        guard !range.isEmpty, range.lowerBound >= 0, range.upperBound <= attributed.length else { return startingX }
        let raw = attributed.string as NSString
        let length = range.count
        var chars = [UTF16.CodeUnit](repeating: 0, count: length)
        raw.getCharacters(&chars, range: NSRange(location: range.lowerBound, length: length))

        var x: CGFloat = startingX
        var segment = NSMutableAttributedString()

        func flushSegment() {
            guard segment.length > 0 else { return }
            let line = CTLineCreateWithAttributedString(segment)
            let width = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
            x += max(0, width)
            segment = NSMutableAttributedString()
        }

        func advanceTab() {
            let stops = paragraphStyle.tabStops
            if let next = stops.first(where: { $0.location > x + 0.001 }) {
                x = next.location
            } else {
                let interval = paragraphStyle.defaultTabInterval > 0 ? paragraphStyle.defaultTabInterval : 28
                x = (floor(x / interval) + 1) * interval
            }
        }

        var index = 0
        while index < length {
            let unit = chars[index]
            if unit == wordJoiner {
                index += 1
                continue
            }
            if unit == 0x09 {
                flushSegment()
                advanceTab()
                index += 1
                continue
            }
            let start = index
            index += 1
            while index < length && chars[index] != wordJoiner && chars[index] != 0x09 {
                index += 1
            }
            segment.append(attributed.attributedSubstring(from: NSRange(location: range.lowerBound + start, length: index - start)))
        }
        flushSegment()
        return x
    }
}

/// 仅为原生显示设置属性。文档会话始终只接收字符变更，保存不序列化属性。
@MainActor
final class SourceStyling {
    var task: Task<Void, Never>?
    private var again = false
    private var force = false
    private var requiresFullInvalidation = true
    private var revision: UInt64 = .max
    var appliedRevision: UInt64 { revision }
    private var generation = 0
    var pending = false
    var applications = 0
    var appliedCharacters = 0
    var lastLatencyMilliseconds = 0.0
    var openMilliseconds = 0.0
    var openDisplayedAt = 0.0
    var openCoreMilliseconds = 0.0
    var openFFIMilliseconds = 0.0
    var openPhases: [String: Double] = [:]
    var lastCoreMilliseconds = 0.0
    var lastFFIMilliseconds = 0.0
    var lastPhases: [String: Double] = [:]
    private var requestedAt = 0.0
    private var requestedRevision: UInt64 = .max
    private var openedAt = 0.0
    private(set) var runs: [SourceStyleRun] = []
    private(set) var codeBlocks: [CodeBlockDescriptor] = []
    private(set) var calloutBlocks: [CalloutBlockDescriptor] = []
    private let syntaxCache = CodeSyntaxCache()
    private var syntaxTextGeneration: UInt64 = 0
    private var cachedRotorRevision: UInt64 = .max
    private var cachedRotorLength = -1
    private var cachedRotorHeadings: [(range: NSRange, level: Int)] = []
    private var attributes: [UInt32: [NSAttributedString.Key: Any]] = [:]
    private var sourceAttributes: [UInt32: [NSAttributedString.Key: Any]] = [:]
    private var fontSize = 0.0
    private(set) var bodyFontFamily: String?
    private(set) var codeFontFamily: String?
    private var dark = false
    private var contrast = false
    private(set) var isReading = false
    private(set) var isSourceMode = false
    /// 侧栏零水平内边距场景（如 Agent 富文本消息）将顶层代码块卡片齐平于列宽 `[0, noticeWidth]` 并内缩正文，避免卡片边缘外溢裁切。
    var flushCodeBlockCards = false
    private var typographyRevision: UInt64?
    private var unresolved: [NSRange] = []
    private struct CachedFootnoteSpan: Equatable {
        let length: Int
        let text: String
    }
    private struct CachedFootnoteMapping {
        let spanIndex: Int
        let intraOffset: Int
        let sourceText: String
        let footnote: EditingTypography.Footnote
    }
    private var cachedFootnoteSpans: [CachedFootnoteSpan]?
    private var cachedFootnoteMappings: [CachedFootnoteMapping] = []
    private var plainTextCachedPath: String?
    private var plainTextCachedText: String?
    private(set) var plainTextSpans: [CodeSyntaxSpan] = []
    private(set) var plainTextDegraded = false
    private var plainTextDirtyRange: NSRange?
    private var plainTextHighlightTask: Task<Void, Never>?
    private var plainTextHighlightGeneration: UInt64 = 0
    #if DEBUG
    private(set) var readingModelRequestsForFootnotes = 0
    #endif

    func reset() {
        generation += 1; task?.cancel(); task = nil
        plainTextHighlightGeneration &+= 1
        plainTextHighlightTask?.cancel(); plainTextHighlightTask = nil
        typographyRevision = nil; unresolved = []
        cachedFootnoteSpans = nil; cachedFootnoteMappings = []
        plainTextCachedPath = nil; plainTextCachedText = nil
        plainTextSpans = []; plainTextDegraded = false; plainTextDirtyRange = nil
        runs = []; codeBlocks = []; calloutBlocks = []; syntaxCache.clear()
        syntaxTextGeneration &+= 1
        cachedRotorRevision = .max; cachedRotorLength = -1; cachedRotorHeadings = []
        attributes = [:]; sourceAttributes = [:]; bodyFontFamily = nil; codeFontFamily = nil
        isSourceMode = false
        revision = .max; force = true; requiresFullInvalidation = true; again = false; pending = false
        openedAt = ProcessInfo.processInfo.systemUptime
        openMilliseconds = 0
        openDisplayedAt = 0
        openPhases = [:]
    }

    func setSourceMode(_ enabled: Bool) {
        guard isSourceMode != enabled else { return }
        isSourceMode = enabled
    }

    func invalidateTypography() {
        typographyRevision = nil
        requiresFullInvalidation = true
        force = true
    }

    func preparePlainTextSyntax(text: String, path: String) {
        preparePlainTextSyntax(text: text, cacheKey: path, syntaxLanguage: HortusFile.syntaxLanguage(for: path))
    }

    func preparePlainTextSyntax(text: String, cacheKey: String, syntaxLanguage: String?) {
        if plainTextCachedPath == cacheKey && plainTextCachedText == text {
            return
        }
        plainTextCachedPath = cacheKey
        plainTextCachedText = text
        let result = PlainTextStyling.highlight(text: text, syntaxLanguage: syntaxLanguage)
        plainTextSpans = result.spans
        plainTextDegraded = result.degraded
    }

    private func installPrecomputedPlainTextSyntax(
        text: String,
        cacheKey: String,
        spans: [CodeSyntaxSpan],
        degraded: Bool
    ) {
        plainTextCachedPath = cacheKey
        plainTextCachedText = text
        plainTextSpans = spans
        plainTextDegraded = degraded
    }

    private func scheduleBackgroundPlainTextHighlight(
        text: String,
        cacheKey: String,
        syntaxLanguage: String?,
        view: DiagramTextView
    ) {
        guard plainTextCachedPath != cacheKey || plainTextCachedText != text else { return }
        plainTextHighlightGeneration &+= 1
        let highlightToken = plainTextHighlightGeneration
        plainTextHighlightTask?.cancel()
        plainTextHighlightTask = Task { @MainActor [weak self, weak view] in
            let computed = await Task.detached(priority: .userInitiated) {
                PlainTextStyling.highlight(text: text, syntaxLanguage: syntaxLanguage)
            }.value
            guard let self, let view, !Task.isCancelled,
                  self.plainTextHighlightGeneration == highlightToken,
                  !view.compositionActive, view.isPlainTextDocument,
                  let storage = view.textStorage, storage.string == text else { return }
            let previousSpans = self.plainTextCachedPath == cacheKey ? self.plainTextSpans : []
            let previousDegraded = self.plainTextDegraded
            self.installPrecomputedPlainTextSyntax(
                text: text,
                cacheKey: cacheKey,
                spans: computed.spans,
                degraded: computed.degraded
            )
            let target: NSRange?
            if previousDegraded != computed.degraded || previousSpans.isEmpty {
                target = NSRange(location: 0, length: storage.length)
            } else {
                target = Self.spanDiffRange(old: previousSpans, new: computed.spans, limit: storage.length)
            }
            guard let invalidationRange = target, invalidationRange.length > 0 else { return }
            view.diagramStorage?.performEditingTransaction {
                storage.edited(.editedAttributes, range: invalidationRange, changeInLength: 0)
            }
            view.needsLayout = true
            view.needsDisplay = true
        }
    }

    func plainTextParagraph(_ source: NSAttributedString, range: NSRange, in view: DiagramTextView) -> NSAttributedString {
        let result = NSMutableAttributedString(attributedString: source)
        let marked = view.compositionActive ? view.markedRange() : NSRange(location: NSNotFound, length: 0)
        if view.compositionActive && marked.location == NSNotFound { return result }
        let base = PlainTextStyling.baseAttributes(fontSize: view.bodyFontSize, codeFont: codeFontFamily ?? view.codeFontFamily)
        func applyBase(_ target: NSRange) {
            let blocked = marked.location == NSNotFound ? NSRange(location: 0, length: 0) : NSIntersectionRange(marked, target)
            if blocked.length == 0 {
                result.setAttributes(base, range: NSRange(location: target.location - range.location, length: target.length))
            } else {
                if target.location < blocked.location {
                    result.setAttributes(base, range: NSRange(location: target.location - range.location, length: blocked.location - target.location))
                }
                if NSMaxRange(target) > NSMaxRange(blocked) {
                    result.setAttributes(base, range: NSRange(location: NSMaxRange(blocked) - range.location, length: NSMaxRange(target) - NSMaxRange(blocked)))
                }
            }
        }
        applyBase(range)
        // 严禁在 @MainActor 布局回调中同步词法高亮；缓存未命中时异步后台计算并在完成后增量失效。
        if !view.compositionActive, let fullText = view.textStorage?.string {
            let language = view.effectivePlainTextSyntaxLanguage
            let cacheKey = view.representedPath + "\u{0}" + (language ?? "")
            if (plainTextCachedPath != cacheKey || plainTextCachedText != fullText),
               plainTextHighlightTask == nil,
               language != nil {
                scheduleBackgroundPlainTextHighlight(
                    text: fullText,
                    cacheKey: cacheKey,
                    syntaxLanguage: language,
                    view: view
                )
            }
        }
        if !plainTextSpans.isEmpty {
            var low = 0, high = plainTextSpans.count
            while low < high {
                let mid = (low + high) / 2
                if NSMaxRange(plainTextSpans[mid].range) <= range.location { low = mid + 1 } else { high = mid }
            }
            var idx = low
            let rangeEnd = NSMaxRange(range)
            while idx < plainTextSpans.count && plainTextSpans[idx].range.location < rangeEnd {
                let span = plainTextSpans[idx]
                idx += 1
                let target = NSIntersectionRange(span.range, range)
                guard target.length > 0 else { continue }
                let color = CodeSyntaxPalette.dynamicColor(for: span.kind)
                let blocked = marked.location == NSNotFound ? NSRange(location: 0, length: 0) : NSIntersectionRange(marked, target)
                if blocked.length == 0 {
                    result.addAttribute(.foregroundColor, value: color,
                                        range: NSRange(location: target.location - range.location, length: target.length))
                } else {
                    if target.location < blocked.location {
                        result.addAttribute(.foregroundColor, value: color,
                                            range: NSRange(location: target.location - range.location, length: blocked.location - target.location))
                    }
                    if NSMaxRange(target) > NSMaxRange(blocked) {
                        result.addAttribute(.foregroundColor, value: color,
                                            range: NSRange(location: NSMaxRange(blocked) - range.location, length: NSMaxRange(target) - NSMaxRange(blocked)))
                    }
                }
            }
        }
        return result
    }

    private static func spanDiffRange(old: [CodeSyntaxSpan], new: [CodeSyntaxSpan], limit: Int) -> NSRange? {
        guard limit > 0 else { return nil }
        var prefix = 0
        let minCount = min(old.count, new.count)
        while prefix < minCount && old[prefix] == new[prefix] {
            prefix += 1
        }
        var oldEnd = old.count
        var newEnd = new.count
        while oldEnd > prefix && newEnd > prefix && old[oldEnd - 1] == new[newEnd - 1] {
            oldEnd -= 1
            newEnd -= 1
        }
        if prefix == oldEnd && prefix == newEnd { return nil }
        var start = limit
        var end = 0
        for index in prefix..<oldEnd {
            start = min(start, old[index].range.location)
            end = max(end, NSMaxRange(old[index].range))
        }
        for index in prefix..<newEnd {
            start = min(start, new[index].range.location)
            end = max(end, NSMaxRange(new[index].range))
        }
        let clampedStart = min(max(0, start), limit)
        let clampedEnd = min(max(clampedStart, end), limit)
        guard clampedEnd > clampedStart else { return nil }
        return NSRange(location: clampedStart, length: clampedEnd - clampedStart)
    }

    func installReadingCodeBlocks(_ blocks: [CodeBlockDescriptor]) {
        codeBlocks = blocks
    }

    func installReadingCallouts(_ blocks: [CalloutBlockDescriptor]) {
        calloutBlocks = blocks.sorted { $0.range.location < $1.range.location }
    }

    func calloutDescriptor(at offset: Int) -> CalloutBlockDescriptor? {
        guard !calloutBlocks.isEmpty, offset >= 0 else { return nil }
        var lower = 0, upper = calloutBlocks.count
        while lower < upper {
            let mid = (lower + upper) / 2
            if NSMaxRange(calloutBlocks[mid].range) <= offset { lower = mid + 1 }
            else { upper = mid }
        }
        guard lower < calloutBlocks.count, NSLocationInRange(offset, calloutBlocks[lower].range) else { return nil }
        return calloutBlocks[lower]
    }

    func calloutDescriptor(overlapping range: NSRange) -> CalloutBlockDescriptor? {
        guard range.length > 0, !calloutBlocks.isEmpty else { return nil }
        var lower = 0, upper = calloutBlocks.count
        while lower < upper {
            let mid = (lower + upper) / 2
            if NSMaxRange(calloutBlocks[mid].range) <= range.location { lower = mid + 1 }
            else { upper = mid }
        }
        guard lower < calloutBlocks.count, NSIntersectionRange(range, calloutBlocks[lower].range).length > 0 else { return nil }
        return calloutBlocks[lower]
    }

    func rebuildEditingCallouts(in source: NSString) {
        guard source.length > 0 else { calloutBlocks = []; return }
        var result: [CalloutBlockDescriptor] = []
        var visitedLineStarts: Set<Int> = []
        let emptyQuoteProbe: SourceStyleMask = [.marker, .quote, .codeBlock]

        func lineMask(at range: NSRange) -> SourceStyleMask {
            var mask = SourceStyleMask()
            overlapping(range) { run, _ in mask.formUnion(SourceStyleMask(rawValue: run.mask)) }
            if mask.intersection(emptyQuoteProbe) == .marker {
                let raw = source.substring(with: range)
                if MacTextUtilities.isEmptyQuoteLine(raw) { mask.insert(.quote) }
            }
            return mask
        }

        for run in runs {
            guard SourceStyleMask(rawValue: run.mask).contains(.callout) else { continue }
            let pos = Int(run.start)
            guard pos >= 0, pos < source.length else { continue }
            let titleLine = source.lineRange(for: NSRange(location: pos, length: 0))
            guard visitedLineStarts.insert(titleLine.location).inserted else { continue }
            let rawTitle = source.substring(with: titleLine)
            guard let rawType = CalloutKind.extractRawType(from: rawTitle) else { continue }
            let kind = CalloutKind.from(rawType: rawType)
            var blockEnd = NSMaxRange(titleLine)
            while blockEnd < source.length {
                let nextLine = source.lineRange(for: NSRange(location: blockEnd, length: 0))
                guard NSMaxRange(nextLine) > blockEnd else { break }
                let nextMask = lineMask(at: nextLine)
                if nextMask.contains(.callout) {
                    let nextRaw = source.substring(with: nextLine)
                    if CalloutKind.extractRawType(from: nextRaw) != nil {
                        break
                    }
                }
                guard nextMask.containsAny(.quoteOrCallout) else { break }
                blockEnd = NSMaxRange(nextLine)
            }
            result.append(CalloutBlockDescriptor(
                range: NSRange(location: titleLine.location, length: blockEnd - titleLine.location),
                titleLine: titleLine,
                kind: kind
            ))
        }
        result.sort { $0.range.location < $1.range.location }
        calloutBlocks = result
    }

    func codeBlock(containing offset: Int) -> CodeBlockDescriptor? {
        var lower = 0, upper = codeBlocks.count
        while lower < upper {
            let mid = (lower + upper) / 2
            if NSMaxRange(codeBlocks[mid].bodyRange) <= offset { lower = mid + 1 }
            else { upper = mid }
        }
        guard lower < codeBlocks.count, NSLocationInRange(offset, codeBlocks[lower].bodyRange) else { return nil }
        return codeBlocks[lower]
    }

    func codeBlock(overlapping range: NSRange) -> CodeBlockDescriptor? {
        guard range.length > 0, !codeBlocks.isEmpty else { return nil }
        var lower = 0, upper = codeBlocks.count
        while lower < upper {
            let mid = (lower + upper) / 2
            if NSMaxRange(codeBlocks[mid].bodyRange) <= range.location { lower = mid + 1 }
            else { upper = mid }
        }
        guard lower < codeBlocks.count, NSIntersectionRange(range, codeBlocks[lower].bodyRange).length > 0 else { return nil }
        return codeBlocks[lower]
    }

    func replaceCodeBlock(matching oldRange: NSRange, with updated: CodeBlockDescriptor) {
        if let idx = codeBlocks.firstIndex(where: { $0.range == oldRange }) {
            codeBlocks[idx] = updated
        } else {
            codeBlocks.append(updated)
            codeBlocks.sort { $0.bodyRange.location < $1.bodyRange.location }
        }
    }

    func rebuildEditingCodeBlocks(in source: NSString) {
        var result: [CodeBlockDescriptor] = []
        var index = 0
        while index < runs.count {
            let run = runs[index]
            let isFenced = SourceStyleMask(rawValue: run.mask).contains(.fencedCode)
            index += 1
            guard isFenced else { continue }
            var end = Int(run.start + run.length)
            while index < runs.count,
                  SourceStyleMask(rawValue: runs[index].mask).contains(.fencedCode),
                  Int(runs[index].start) == end {
                end += Int(runs[index].length)
                index += 1
            }
            let start = Int(run.start)
            guard start >= 0, end > start, end <= source.length else { continue }
            var cursor = start
            while cursor < end {
                let first = source.lineRange(for: NSRange(location: cursor, length: 0))
                let bodyStart = NSMaxRange(first)
                guard bodyStart > cursor, bodyStart <= source.length else { break }
                let openingRaw = source.substring(with: first)
                guard let openInfo = CodeSyntaxHighlighter.parseOpeningFence(line: openingRaw) else {
                    cursor = bodyStart
                    continue
                }
                var closeLine: NSRange?
                var closeInfo: CodeSyntaxHighlighter.ClosingFenceInfo?
                var scan = bodyStart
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
                let blockEnd = closeLine.map(NSMaxRange) ?? end
                cursor = blockEnd
                if openInfo.language?.lowercased() == "mermaid" { continue }
                let bodyEnd = closeLine?.location ?? min(end, source.length)
                guard bodyEnd > bodyStart else { continue }
                let closingRange = closeLine ?? NSRange(location: bodyEnd, length: 0)
                let fullRange = closeLine.map { NSUnionRange(first, $0) }
                    ?? NSRange(location: first.location, length: bodyEnd - first.location)
                let topLevel = openInfo.isTopLevel && (closeInfo?.isTopLevel == true)
                result.append(CodeBlockDescriptor(
                    range: fullRange,
                    openingLine: first,
                    closingLine: closingRange,
                    bodyRange: NSRange(location: bodyStart, length: bodyEnd - bodyStart),
                    language: openInfo.language,
                    fenceChar: openInfo.fenceChar,
                    fenceCount: openInfo.fenceCount,
                    isFenced: true,
                    isTopLevel: topLevel
                ))
            }
        }
        result.sort { $0.bodyRange.location < $1.bodyRange.location }
        codeBlocks = result
    }
    func schedule(
        view: DiagramTextView,
        document: NoteDocument?,
        size: Double,
        bodyFont: String? = nil,
        codeFont: String? = nil,
        force: Bool = false
    ) {
        guard let document, !view.compositionActive else { return }
        let dark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let contrast = view.increasedContrast
        let resolvedBody = bodyFont ?? view.bodyFontFamily
        let resolvedCode = codeFont ?? view.codeFontFamily
        if fontSize != size || bodyFontFamily != resolvedBody || codeFontFamily != resolvedCode
            || self.dark != dark || self.contrast != contrast || isReading != view.isReading
            || isSourceMode != view.sourceMode {
            let metricsChanged = fontSize != size || bodyFontFamily != resolvedBody || codeFontFamily != resolvedCode
                || self.dark != dark || self.contrast != contrast
            fontSize = size
            bodyFontFamily = resolvedBody
            codeFontFamily = resolvedCode
            self.dark = dark
            self.contrast = contrast
            isReading = view.isReading
            isSourceMode = view.sourceMode
            if metricsChanged {
                attributes = [:]
                sourceAttributes = [:]
            }
            self.force = true
            requiresFullInvalidation = true
        }
        if force { requiresFullInvalidation = true }
        self.force = self.force || force
        guard self.force || revision != document.revision || (view.isLivePreviewDocument && typographyRevision != document.revision) else { return }
        // 原生字符通知、提交通知与 SwiftUI 更新可能指向同一次编辑。
        guard !pending || requestedRevision != document.revision || self.force else { return }
        requestedRevision = document.revision
        pending = true; again = true; requestedAt = ProcessInfo.processInfo.systemUptime
        guard task == nil else { return }
        let token = generation
        let first = document.initialSourceStyles ?? Self.request(document.io, since: revision, force: self.force)
        document.initialSourceStyles = nil
        self.force = false; again = false
        task = Task { [weak self, weak view, weak document] in
            guard let self, let view, let document else { return }
            defer { if token == generation { task = nil; pending = false } }
            var next = first
            while token == generation && !Task.isCancelled {
                guard !view.compositionActive else { return }
                do {
                    let styles = try await next.value
                    guard token == generation, !Task.isCancelled else { return }
                    guard !view.compositionActive else { self.force = true; return }
                    // 切入编辑态时预计算可能先于 NSTextStorage 装入。空表面不能消费非空正文的修订。
                    if styles.revision == document.revision,
                       view.sourceUTF16Length > 0 || styles.runs.isEmpty {
                        // 纯文本词法高亮移出 @MainActor：在后台线程完成高亮计算后再提交主线程增量失效。
                        if view.isPlainTextDocument, let storage = view.textStorage, storage.length > 0 {
                            let language = view.effectivePlainTextSyntaxLanguage
                            let cacheKey = view.representedPath + "\u{0}" + (language ?? "")
                            let fullString = storage.string
                            if plainTextCachedPath != cacheKey || plainTextCachedText != fullString {
                                let computed = await Task.detached(priority: .userInitiated) {
                                    PlainTextStyling.highlight(text: fullString, syntaxLanguage: language)
                                }.value
                                guard token == generation, !Task.isCancelled else { return }
                                guard !view.compositionActive else { self.force = true; return }
                                if styles.revision != document.revision || view.textStorage?.string != fullString {
                                    again = true
                                    continue
                                }
                                plainTextHighlightGeneration &+= 1
                                plainTextHighlightTask?.cancel()
                                plainTextHighlightTask = nil
                                let precomputed = (cacheKey: cacheKey, text: fullString, spans: computed.spans, degraded: computed.degraded)
                                lastCoreMilliseconds = styles.coreMilliseconds; lastFFIMilliseconds = styles.ffiMilliseconds
                                let applyStart = ProcessInfo.processInfo.systemUptime
                                let invalidated: Bool = {
                                    view.editingCoordinator?.willApplyStyles()
                                    defer { view.editingCoordinator?.didApplyStyles(markInitialReady: false) }
                                    return apply(styles.runs, to: view, precomputedPlainText: precomputed)
                                }()
                                revision = styles.revision
                                do {
                                    view.editingCoordinator?.willApplyStyles()
                                    defer { view.editingCoordinator?.didApplyStyles(markInitialReady: true) }
                                    if invalidated {
                                        view.layoutSubtreeIfNeeded()
                                    }
                                }
                                if invalidated {
                                    view.displayIfNeeded()
                                }
                                lastPhases = ["queue_ms": styles.queuedMilliseconds, "core_ms": styles.coreMilliseconds,
                                    "ffi_ms": styles.ffiMilliseconds, "main_wait_ms": (applyStart - styles.decodedAt) * 1000,
                                    "apply_display_ms": (ProcessInfo.processInfo.systemUptime - applyStart) * 1000]
                                lastLatencyMilliseconds = (ProcessInfo.processInfo.systemUptime - requestedAt) * 1000
                                if openMilliseconds == 0 {
                                    openDisplayedAt = ProcessInfo.processInfo.systemUptime
                                    openMilliseconds = (openDisplayedAt - openedAt) * 1000
                                    openCoreMilliseconds = lastCoreMilliseconds; openFFIMilliseconds = lastFFIMilliseconds
                                    openPhases = lastPhases
                                }
                                if !again { return }
                                again = false
                                next = Self.request(document.io, since: revision, force: self.force)
                                self.force = false
                                continue
                            }
                        }
                        lastCoreMilliseconds = styles.coreMilliseconds; lastFFIMilliseconds = styles.ffiMilliseconds
                        let applyStart = ProcessInfo.processInfo.systemUptime
                        let invalidated: Bool = {
                            view.editingCoordinator?.willApplyStyles()
                            defer { view.editingCoordinator?.didApplyStyles(markInitialReady: false) }
                            return apply(styles.runs, to: view)
                        }()
                        revision = styles.revision
                        if view.isLivePreviewDocument, typographyRevision != styles.revision {
                            let semanticRuns = runs
                            let precomputedCodeBlocks = codeBlocks
                            let beginsWithPropertiesFence = view.textStorage.map {
                                $0.length >= 4 && $0.mutableString.substring(to: 3) == "---"
                            } ?? false
                            let hasFootnotes = semanticRuns.contains(where: { SourceStyleMask(rawValue: $0.mask).contains(.footnote) })
                            let needsAnalysis = beginsWithPropertiesFence
                                || hasFootnotes
                                || !precomputedCodeBlocks.isEmpty
                                || semanticRuns.contains(where: { SourceStyleMask(rawValue: $0.mask).containsAny([.frontmatter, .comment]) })
                            let analyzed: EditingTypography
                            if !needsAnalysis {
                                cachedFootnoteSpans = nil
                                cachedFootnoteMappings = []
                                analyzed = EditingTypography()
                            } else if let localText = view.textStorage?.string,
                                      (localText as NSString).length == view.sourceUTF16Length,
                                      !hasFootnotes {
                                // 热路径：无脚注时直接复用已扫描 codeBlocks，零重复围栏扫描。
                                cachedFootnoteSpans = nil
                                cachedFootnoteMappings = []
                                analyzed = EditingTypography(
                                    text: localText,
                                    runs: semanticRuns,
                                    reading: nil,
                                    precomputedCodeBlocks: precomputedCodeBlocks
                                )
                            } else if let localText = view.textStorage?.string,
                                      (localText as NSString).length == view.sourceUTF16Length,
                                      hasFootnotes,
                                      let spans = Self.extractFootnoteSpans(runs: semanticRuns, in: localText as NSString),
                                      let cached = cachedFootnoteSpans,
                                      cached == spans.map({ CachedFootnoteSpan(length: $0.range.length, text: $0.text) }),
                                      let remapped = Self.remapCachedFootnotes(cachedFootnoteMappings, spans: spans, in: localText as NSString) {
                                // 脚注区间内容与顺序未变化时直接按新偏移重映射缓存脚注，跳过 readingModelSince 重建。
                                var built = EditingTypography(
                                    text: localText,
                                    runs: semanticRuns,
                                    reading: nil,
                                    precomputedCodeBlocks: precomputedCodeBlocks
                                )
                                built.footnotes = remapped
                                analyzed = built
                            } else {
                                // 仅在脚注相关掩码区间真正变化（或本地存储不可用）时向 Rust 请求 readingModelSince。
                                let storageText = view.textStorage?.string
                                let localSpans = (hasFootnotes && storageText != nil)
                                    ? Self.extractFootnoteSpans(runs: semanticRuns, in: storageText! as NSString)
                                    : nil
                                let fetched = try await document.io.perform { session -> (String?, ReadingViewModel?) in
                                    let text: String?
                                    if let localText = storageText {
                                        text = localText
                                    } else {
                                        text = try session.initial().text
                                    }
                                    let reading = hasFootnotes
                                        ? try ReadingViewModel(session.readingModelSince(since: .max))
                                        : nil
                                    return (text, reading)
                                }
                                guard token == generation, !Task.isCancelled else { return }
                                if hasFootnotes {
                                    #if DEBUG
                                    readingModelRequestsForFootnotes += 1
                                    #endif
                                }
                                if let text = fetched.0 {
                                    let built = EditingTypography(
                                        text: text,
                                        runs: semanticRuns,
                                        reading: fetched.1,
                                        precomputedCodeBlocks: precomputedCodeBlocks
                                    )
                                    analyzed = built
                                    if hasFootnotes {
                                        let textNS = text as NSString
                                        let spansForCache = localSpans ?? Self.extractFootnoteSpans(runs: semanticRuns, in: textNS)
                                        if let spansForCache {
                                            var mappings: [CachedFootnoteMapping] = []
                                            var allMatched = true
                                            for (start, footnote) in built.footnotes.sorted(by: { $0.key < $1.key }) {
                                                let noteRange = NSRange(location: start, length: footnote.length)
                                                guard start >= 0, NSMaxRange(noteRange) <= textNS.length,
                                                      let idx = spansForCache.firstIndex(where: {
                                                          NSIntersectionRange(noteRange, $0.range).length > 0
                                                      }) else {
                                                    allMatched = false
                                                    break
                                                }
                                                mappings.append(CachedFootnoteMapping(
                                                    spanIndex: idx,
                                                    intraOffset: start - spansForCache[idx].range.location,
                                                    sourceText: textNS.substring(with: noteRange),
                                                    footnote: footnote
                                                ))
                                            }
                                            if allMatched {
                                                cachedFootnoteSpans = spansForCache.map {
                                                    CachedFootnoteSpan(length: $0.range.length, text: $0.text)
                                                }
                                                cachedFootnoteMappings = mappings
                                            } else {
                                                cachedFootnoteSpans = nil
                                                cachedFootnoteMappings = []
                                            }
                                        } else {
                                            cachedFootnoteSpans = nil
                                            cachedFootnoteMappings = []
                                        }
                                    } else {
                                        cachedFootnoteSpans = nil
                                        cachedFootnoteMappings = []
                                    }
                                } else {
                                    analyzed = EditingTypography()
                                }
                            }
                            if styles.revision == document.revision && !view.compositionActive {
                                view.editingCoordinator?.willApplyStyles()
                                defer { view.editingCoordinator?.didApplyStyles(markInitialReady: false) }
                                view.installEditingTypography(analyzed)
                                typographyRevision = styles.revision
                            }
                        }
                        do {
                            view.editingCoordinator?.willApplyStyles()
                            defer { view.editingCoordinator?.didApplyStyles(markInitialReady: true) }
                            if invalidated {
                                view.layoutSubtreeIfNeeded()
                            }
                        }
                        if invalidated {
                            view.displayIfNeeded()
                        }
                        lastPhases = ["queue_ms": styles.queuedMilliseconds, "core_ms": styles.coreMilliseconds,
                            "ffi_ms": styles.ffiMilliseconds, "main_wait_ms": (applyStart - styles.decodedAt) * 1000,
                            "apply_display_ms": (ProcessInfo.processInfo.systemUptime - applyStart) * 1000]
                        lastLatencyMilliseconds = (ProcessInfo.processInfo.systemUptime - requestedAt) * 1000
                        if openMilliseconds == 0 {
                            openDisplayedAt = ProcessInfo.processInfo.systemUptime
                            openMilliseconds = (openDisplayedAt - openedAt) * 1000
                            openCoreMilliseconds = lastCoreMilliseconds; openFFIMilliseconds = lastFFIMilliseconds
                            openPhases = lastPhases
                        }
                    } else if styles.revision != document.revision {
                        again = true
                    } else {
                        // styles.revision == document.revision 但空存储遇到非空 runs（reload 尚未写入存储）：
                        // 标记强制重刷并在短暂让步后重试，杜绝 awaitingInitialStyles 永久等待。
                        self.force = true
                        requiresFullInvalidation = true
                        try await Task.sleep(for: .milliseconds(16))
                        guard token == generation, !Task.isCancelled else { return }
                        if view.sourceUTF16Length > 0 || (view.textStorage?.length ?? 0) > 0 {
                            again = true
                        } else {
                            view.editingCoordinator?.markInitialStylesReady()
                        }
                    }
                } catch {
                    guard token == generation, !Task.isCancelled else { return }
                    view.diagramIssue = L10n.string("Diagram analysis failed")
                    view.editingCoordinator?.markInitialStylesReady()
                    return
                }
                guard again else { return }
                again = false
                next = Self.request(document.io, since: revision, force: self.force)
                self.force = false
            }
        }
    }
    private static func remapCachedFootnotes(
        _ mappings: [CachedFootnoteMapping],
        spans: [(range: NSRange, text: String)],
        in source: NSString
    ) -> [Int: EditingTypography.Footnote]? {
        var result: [Int: EditingTypography.Footnote] = [:]
        result.reserveCapacity(mappings.count)
        for mapping in mappings {
            guard mapping.spanIndex < spans.count else { return nil }
            let start = spans[mapping.spanIndex].range.location + mapping.intraOffset
            let range = NSRange(location: start, length: mapping.footnote.length)
            guard start >= 0, NSMaxRange(range) <= source.length,
                  source.substring(with: range) == mapping.sourceText else {
                return nil
            }
            result[start] = mapping.footnote
        }
        return result
    }

    private static func extractFootnoteSpans(runs: [SourceStyleRun], in source: NSString) -> [(range: NSRange, text: String)]? {
        var result: [(range: NSRange, text: String)] = []
        var index = 0
        while index < runs.count {
            let run = runs[index]
            index += 1
            guard SourceStyleMask(rawValue: run.mask).contains(.footnote) else { continue }
            let start = Int(run.start)
            var end = start + Int(run.length)
            while index < runs.count, SourceStyleMask(rawValue: runs[index].mask).contains(.footnote), Int(runs[index].start) == end {
                end += Int(runs[index].length)
                index += 1
            }
            guard start >= 0, end >= start, end <= source.length else { return nil }
            let range = NSRange(location: start, length: end - start)
            result.append((range: range, text: source.substring(with: range)))
        }
        return result
    }

    nonisolated static func request(_ io: DocumentIO, since: UInt64, force: Bool) -> Task<StyleBatch, Error> {
        // 在字符通知里立即启动后台分析，与原生编辑事务余下的主线程工作并行。
        let queuedAt = ProcessInfo.processInfo.systemUptime
        return Task.detached(priority: .userInitiated) {
            try await io.perform { session in
                let start = ProcessInfo.processInfo.systemUptime
                let wire = try session.sourceStyles(since: since, force: force)
                let ffi = (ProcessInfo.processInfo.systemUptime - start) * 1000
                let runs = StyleBatch.decodeRuns(wire.packedRuns)
                return StyleBatch(revision: wire.revision, runs: runs, coreMilliseconds: Double(wire.analysisMicros) / 1000, ffiMilliseconds: ffi,
                    queuedMilliseconds: (start - queuedAt) * 1000, decodedAt: ProcessInfo.processInfo.systemUptime)
            }
        }
    }
    private func firstRun(endingAfter position: UInt64) -> Int {
        var low = 0, high = runs.count
        while low < high {
            let mid = (low + high) / 2
            if runs[mid].start + runs[mid].length <= position { low = mid + 1 } else { high = mid }
        }
        return low
    }
    func mask(at position: Int) -> UInt32 {
        let index = firstRun(endingAfter: UInt64(max(0, position)))
        guard index < runs.count, runs[index].start <= UInt64(max(0, position)) else { return 0 }
        return runs[index].mask
    }
    func overlapping(_ range: NSRange, _ body: (SourceStyleRun, NSRange) -> Void) {
        var index = firstRun(endingAfter: UInt64(range.location))
        while index < runs.count, runs[index].start < UInt64(NSMaxRange(range)) {
            let run = runs[index]
            let intersection = NSIntersectionRange(range, NSRange(location: Int(run.start), length: Int(run.length)))
            if intersection.length > 0 { body(run, intersection) }
            index += 1
        }
    }
    func shift(for range: NSRange, delta: Int) {
        syntaxTextGeneration &+= 1
        cachedRotorLength = -1
        unresolved = unresolved.compactMap { item in
            if NSMaxRange(range) <= item.location {
                return NSRange(location: item.location + delta, length: item.length)
            }
            return range.location >= NSMaxRange(item) ? item : nil
        }
        codeBlocks = codeBlocks.compactMap { block in
            if NSMaxRange(range) <= block.range.location {
                return CodeBlockDescriptor(
                    range: NSRange(location: block.range.location + delta, length: block.range.length),
                    openingLine: NSRange(location: block.openingLine.location + delta, length: block.openingLine.length),
                    closingLine: NSRange(location: block.closingLine.location + delta, length: block.closingLine.length),
                    bodyRange: NSRange(location: block.bodyRange.location + delta, length: block.bodyRange.length),
                    language: block.language,
                    fenceChar: block.fenceChar,
                    fenceCount: block.fenceCount,
                    isFenced: block.isFenced,
                    isTopLevel: block.isTopLevel
                )
            }
            if range.location >= NSMaxRange(block.range) { return block }
            if block.isFenced,
               range.location >= block.bodyRange.location,
               NSMaxRange(range) <= block.closingLine.location {
                let newBodyLen = max(0, block.bodyRange.length + delta)
                guard newBodyLen > 0 else { return nil }
                let newBody = NSRange(location: block.bodyRange.location, length: newBodyLen)
                let newClosing = NSRange(location: block.closingLine.location + delta, length: block.closingLine.length)
                let newFull = NSRange(location: block.range.location, length: max(0, block.range.length + delta))
                return CodeBlockDescriptor(
                    range: newFull,
                    openingLine: block.openingLine,
                    closingLine: newClosing,
                    bodyRange: newBody,
                    language: block.language,
                    fenceChar: block.fenceChar,
                    fenceCount: block.fenceCount,
                    isFenced: block.isFenced,
                    isTopLevel: block.isTopLevel
                )
            }
            return nil
        }
        calloutBlocks = calloutBlocks.compactMap { block in
            if NSMaxRange(range) <= block.range.location {
                return CalloutBlockDescriptor(
                    range: NSRange(location: block.range.location + delta, length: block.range.length),
                    titleLine: NSRange(location: block.titleLine.location + delta, length: block.titleLine.length),
                    kind: block.kind
                )
            }
            if range.location >= NSMaxRange(block.range) { return block }
            if range.location >= NSMaxRange(block.titleLine) && NSMaxRange(range) <= NSMaxRange(block.range) {
                let newLen = max(block.titleLine.length, block.range.length + delta)
                return CalloutBlockDescriptor(
                    range: NSRange(location: block.range.location, length: newLen),
                    titleLine: block.titleLine,
                    kind: block.kind
                )
            }
            return nil
        }
        if !plainTextSpans.isEmpty {
            let editEnd = NSMaxRange(range)
            plainTextSpans = plainTextSpans.compactMap { span in
                if editEnd <= span.range.location {
                    return CodeSyntaxSpan(
                        range: NSRange(location: span.range.location + delta, length: span.range.length),
                        kind: span.kind
                    )
                }
                if range.location >= NSMaxRange(span.range) {
                    return span
                }
                return nil
            }
        }
        if plainTextCachedPath != nil {
            plainTextCachedText = nil
            let edited = NSRange(location: range.location, length: max(0, range.length + delta))
            if let existing = plainTextDirtyRange {
                let start = min(existing.location, edited.location)
                let end = max(max(0, NSMaxRange(existing) + delta), NSMaxRange(edited))
                plainTextDirtyRange = NSRange(location: start, length: max(0, end - start))
            } else {
                plainTextDirtyRange = edited
            }
        }
        let end = NSMaxRange(range)
        for index in firstRun(endingAfter: UInt64(range.location))..<runs.count {
            var run = runs[index]
            var start = Int(run.start), tail = Int(run.start + run.length)
            if start >= end { start += delta } else if start > range.location { start = range.location }
            if tail >= end { tail += delta } else if tail > range.location { tail = range.location }
            run.start = UInt64(max(0, start)); run.length = UInt64(max(0, tail - start))
            runs[index] = run
        }
    }
    @discardableResult
    func apply(
        _ patch: [SourceStyleRun],
        to view: DiagramTextView,
        precomputedPlainText: (cacheKey: String, text: String, spans: [CodeSyntaxSpan], degraded: Bool)? = nil
    ) -> Bool {
        guard !view.compositionActive, let storage = view.textStorage else { return false }
        syntaxTextGeneration &+= 1
        cachedRotorLength = -1
        if view.isPlainTextDocument {
            let effectiveSize = fontSize > 0 ? fontSize : view.bodyFontSize
            let effectiveCodeFont = codeFontFamily ?? view.codeFontFamily
            let base = PlainTextStyling.baseAttributes(fontSize: effectiveSize, codeFont: effectiveCodeFont)
            view.sourceTypingAttributes = base
            view.defaultParagraphStyle = base[.paragraphStyle] as? NSParagraphStyle
            view.typingAttributes = base
            runs = []; codeBlocks = []; calloutBlocks = []; unresolved = []
            let language = view.effectivePlainTextSyntaxLanguage
            let cacheKey = view.representedPath + "\u{0}" + (language ?? "")
            if storage.length == 0 {
                plainTextCachedPath = cacheKey
                plainTextCachedText = ""
                plainTextSpans = []
                plainTextDegraded = false
                plainTextDirtyRange = nil
                requiresFullInvalidation = false
                return false
            }
            let start = ProcessInfo.processInfo.systemUptime
            let fullInvalidate = requiresFullInvalidation || plainTextCachedPath != cacheKey
            requiresFullInvalidation = false
            let previousSpans = fullInvalidate ? [] : plainTextSpans
            let previousDegraded = plainTextDegraded
            let dirty = plainTextDirtyRange
            plainTextDirtyRange = nil
            let fullString = storage.string
            let fullNS = fullString as NSString
            if let precomputedPlainText,
               precomputedPlainText.cacheKey == cacheKey,
               precomputedPlainText.text == fullString {
                installPrecomputedPlainTextSyntax(
                    text: precomputedPlainText.text,
                    cacheKey: precomputedPlainText.cacheKey,
                    spans: precomputedPlainText.spans,
                    degraded: precomputedPlainText.degraded
                )
            } else if plainTextCachedPath != cacheKey || plainTextCachedText != fullString {
                if language == nil {
                    installPrecomputedPlainTextSyntax(text: fullString, cacheKey: cacheKey, spans: [], degraded: false)
                } else {
                    scheduleBackgroundPlainTextHighlight(
                        text: fullString,
                        cacheKey: cacheKey,
                        syntaxLanguage: language,
                        view: view
                    )
                }
            }
            let targetRange: NSRange?
            if fullInvalidate || previousDegraded != plainTextDegraded {
                targetRange = NSRange(location: 0, length: storage.length)
            } else {
                var invalidRange = Self.spanDiffRange(old: previousSpans, new: plainTextSpans, limit: storage.length)
                if let dirty {
                    let clampedLoc = min(max(0, dirty.location), storage.length)
                    let clampedEnd = min(storage.length, max(clampedLoc, NSMaxRange(dirty)))
                    let lineCovered = fullNS.lineRange(for: NSRange(location: clampedLoc, length: clampedEnd - clampedLoc))
                    invalidRange = invalidRange.map { NSUnionRange($0, lineCovered) } ?? lineCovered
                }
                targetRange = invalidRange
            }
            guard let invalidationRange = targetRange, invalidationRange.length > 0 else {
                applications += 1
                #if DEBUG
                view.recordMainWork(since: start)
                #endif
                return false
            }
            view.diagramStorage?.performEditingTransaction {
                if fullInvalidate {
                    storage.setAttributes(base, range: NSRange(location: 0, length: storage.length))
                }
                storage.edited(.editedAttributes, range: invalidationRange, changeInLength: 0)
            }
            if fullInvalidate {
                view.reconfigureVisibleFragments()
                if let diagramStorage = view.diagramStorage {
                    view.textLayoutManager?.invalidateLayout(for: diagramStorage.documentRange)
                }
            }
            appliedCharacters += invalidationRange.length
            applications += 1
            view.needsLayout = true
            view.needsDisplay = true
            #if DEBUG
            view.recordMainWork(since: start)
            #endif
            return true
        }
        isSourceMode = view.sourceMode
        let base = style(view.isMermaidDocument ? SourceStyleMask.codeBlock.rawValue : 0, sourceMode: view.sourceMode)
        view.sourceTypingAttributes = base; view.defaultParagraphStyle = base[.paragraphStyle] as? NSParagraphStyle
        view.typingAttributes = base
        if storage.length == 0 { runs = []; return false }
        guard let head = patch.first, let tail = patch.last else { return false }
        let start = ProcessInfo.processInfo.systemUptime
        let lower = head.start, upper = tail.start + tail.length
        let range = NSRange(location: Int(lower), length: Int(upper - lower))
        guard NSMaxRange(range) <= storage.length else { return false }
        let initial = runs.isEmpty
        let fullInvalidate = initial || requiresFullInvalidation
        requiresFullInvalidation = false
        let previousRuns = fullInvalidate ? [] : runs
        if lower == 0 && upper == UInt64(storage.length) { runs = patch }
        else {
            let a = firstRun(endingAfter: lower)
            var b = firstRun(endingAfter: upper)
            if b < runs.count && runs[b].start < upper { b += 1 }
            var replacement: [SourceStyleRun] = []
            if a < runs.count && runs[a].start < lower {
                replacement.append(SourceStyleRun(start: runs[a].start, length: lower - runs[a].start, mask: runs[a].mask))
            }
            replacement.append(contentsOf: patch)
            if b > 0 && runs[b - 1].start + runs[b - 1].length > upper {
                let old = runs[b - 1]
                replacement.append(SourceStyleRun(start: upper, length: old.start + old.length - upper, mask: old.mask))
            }
            runs.replaceSubrange(a..<b, with: replacement)
        }
        if !view.isReading && !view.isMermaidDocument {
            let mayHaveFenced = !codeBlocks.isEmpty
                || patch.contains(where: { SourceStyleMask(rawValue: $0.mask).contains(.fencedCode) })
            if mayHaveFenced {
                rebuildEditingCodeBlocks(in: storage.mutableString)
            }
            let mayHaveCallout = !calloutBlocks.isEmpty
                || patch.contains(where: { SourceStyleMask(rawValue: $0.mask).contains(.callout) })
            if mayHaveCallout {
                rebuildEditingCallouts(in: storage.mutableString)
            }
        }
        // 原始存储只保留统一的正文属性；语义样式在等长的显示段落中生成。
        // 变更通知仅使受影响段落失效，不把样式写进文本或撤销记录。
        // 当并发编辑导致 Rust 回退返回全篇样式时，按实际字符掩码差异收窄失效范围，避免整篇重建导致长文高度塌缩与滚动条跳动。
        let effectiveRange: NSRange?
        if fullInvalidate {
            effectiveRange = range
        } else {
            effectiveRange = Self.maskDiffRange(old: previousRuns, new: runs, limit: storage.length)
        }
        guard let targetRange = effectiveRange else {
            applications += 1
            #if DEBUG
            view.recordMainWork(since: start)
            #endif
            return false
        }
        // 若样式变更完全落在已折叠的可视化表格/媒体段落内，显示段落为不可见占位且不消费源码样式，无需触发布局失效。
        if !fullInvalidate,
           view.projectedMediaParagraphs.contains(where: {
               targetRange.location >= $0.location && NSMaxRange(targetRange) <= NSMaxRange($0)
           }) {
            appliedCharacters += targetRange.length
            applications += 1
            #if DEBUG
            view.recordMainWork(since: start)
            #endif
            return false
        }
        var invalidationRange = targetRange
        if !initial && view.isLivePreviewDocument,
           let follow = MacTypography.followingListBlockRange(in: storage.mutableString, after: targetRange, styling: self) {
            invalidationRange = NSUnionRange(invalidationRange, follow)
        }
        view.diagramStorage?.performEditingTransaction {
            if initial || fullInvalidate { storage.setAttributes(base, range: NSRange(location: 0, length: storage.length)) }
            storage.edited(.editedAttributes, range: invalidationRange, changeInLength: 0)
        }
        if fullInvalidate {
            view.reconfigureVisibleFragments()
            if let diagramStorage = view.diagramStorage {
                view.textLayoutManager?.invalidateLayout(for: diagramStorage.documentRange)
            }
        }
        appliedCharacters += targetRange.length; applications += 1
        view.needsLayout = true; view.needsDisplay = true
        #if DEBUG
        view.recordMainWork(since: start)
        #endif
        return true
    }

    /// 逐边界比较新旧样式 run 掩码，返回掩码实际发生变化的最小连续 UTF-16 范围（无变化返回 nil）。
    private static func maskDiffRange(old: [SourceStyleRun], new: [SourceStyleRun], limit: Int) -> NSRange? {
        guard limit > 0 else { return nil }
        let uLimit = UInt64(limit)
        func sameRun(_ lhs: SourceStyleRun, _ rhs: SourceStyleRun) -> Bool {
            lhs.start == rhs.start && lhs.length == rhs.length && lhs.mask == rhs.mask
        }
        var prefix = 0
        let minCount = min(old.count, new.count)
        while prefix < minCount && sameRun(old[prefix], new[prefix]) {
            prefix += 1
        }
        var oldEnd = old.count
        var newEnd = new.count
        while oldEnd > prefix && newEnd > prefix && sameRun(old[oldEnd - 1], new[newEnd - 1]) {
            oldEnd -= 1
            newEnd -= 1
        }
        if prefix == oldEnd && prefix == newEnd { return nil }

        var pos: UInt64 = prefix > 0 ? min(uLimit, new[prefix - 1].start + new[prefix - 1].length) : 0
        let endLimit: UInt64 = newEnd < new.count ? min(uLimit, new[newEnd].start) : uLimit
        var a = prefix
        var b = prefix
        var diffStart: UInt64?
        var diffEnd: UInt64 = 0

        while pos < endLimit {
            while a < oldEnd && (old[a].length == 0 || old[a].start + old[a].length <= pos) { a += 1 }
            while b < newEnd && (new[b].length == 0 || new[b].start + new[b].length <= pos) { b += 1 }
            let oldRun = a < oldEnd ? old[a] : nil
            let newRun = b < newEnd ? new[b] : nil
            let oldMask: UInt32 = oldRun.flatMap { ($0.start <= pos && pos < $0.start + $0.length) ? $0.mask : nil } ?? 0
            let newMask: UInt32 = newRun.flatMap { ($0.start <= pos && pos < $0.start + $0.length) ? $0.mask : nil } ?? 0

            func nextEdge(_ run: SourceStyleRun?) -> UInt64 {
                guard let run else { return endLimit }
                if run.start > pos { return min(run.start, endLimit) }
                return min(run.start + run.length, endLimit)
            }
            let nextPos = min(nextEdge(oldRun), nextEdge(newRun))
            let stepEnd = nextPos > pos ? nextPos : min(pos + 1, endLimit)
            if oldMask != newMask {
                if diffStart == nil { diffStart = pos }
                diffEnd = stepEnd
            }
            pos = stepEnd
        }

        guard let start = diffStart, diffEnd > start else { return nil }
        return NSRange(location: Int(start), length: Int(diffEnd - start))
    }
    func updateUnresolved(_ next: [NSRange], in view: DiagramTextView) {
        guard next != unresolved, !view.compositionActive, let storage = view.textStorage else { return }
        let changed = LivePreviewProjection.symmetricDifference(old: unresolved, new: next, limit: storage.length)
        unresolved = next
        view.diagramStorage?.performEditingTransaction {
            for range in changed { storage.edited(.editedAttributes, range: range, changeInLength: 0) }
        }
        view.needsLayout = true
        view.needsDisplay = true
    }

    func paragraph(_ source: NSAttributedString, range: NSRange, in view: DiagramTextView) -> NSAttributedString {
        let result = NSMutableAttributedString(attributedString: source)
        let marked = view.compositionActive ? view.markedRange() : NSRange(location: NSNotFound, length: 0)
        // setMarkedText 调用原生实现前，组合范围尚未建立，此时完整保留原生属性。
        if view.compositionActive && marked.location == NSNotFound { return result }
        let isMmd = view.isMermaidDocument
        let dark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let hc = view.increasedContrast
        let useInlinePills = !isMmd && !view.sourceMode && (view.isReading || view.shouldUseLivePreview(for: range))
        let codeMask: UInt32 = isMmd ? SourceStyleMask.codeBlock.rawValue : 0
        func apply(_ attributes: [NSAttributedString.Key: Any], _ target: NSRange) {
            let blocked = marked.location == NSNotFound ? NSRange(location: 0, length: 0) : NSIntersectionRange(marked, target)
            if blocked.length == 0 { result.setAttributes(attributes, range: NSRange(location: target.location - range.location, length: target.length)) }
            else {
                if target.location < blocked.location { result.setAttributes(attributes, range: NSRange(location: target.location - range.location, length: blocked.location - target.location)) }
                if NSMaxRange(target) > NSMaxRange(blocked) { result.setAttributes(attributes, range: NSRange(location: NSMaxRange(blocked) - range.location, length: NSMaxRange(target) - NSMaxRange(blocked))) }
            }
        }
        func styledAttributes(for maskValue: UInt32, at location: Int) -> [NSAttributedString.Key: Any] {
            var attrs = style(maskValue, sourceMode: view.sourceMode)
            let m = SourceStyleMask(rawValue: maskValue)
            if m.contains(.calloutTitle) && !view.sourceMode {
                let kind = calloutDescriptor(at: location)?.kind ?? .note
                attrs.merge(MacTypography.calloutTitleAttributes(fontSize: fontSize, bodyFont: bodyFontFamily, kind: kind, dark: dark, increasedContrast: hc)) { _, title in title }
            }
            if useInlinePills && !m.containsAny([.codeBlock, .fencedCode, .marker]) {
                var pillMask = InlinePillMask()
                if m.contains(.inlineCode) { pillMask.insert(.inlineCode) }
                if m.contains(.tag) {
                    pillMask.insert(.tag)
                    attrs[.foregroundColor] = InlinePillTheme.dynamicTagTextColor
                }
                if m.contains(.highlight) { pillMask.insert(.highlight) }
                if !pillMask.isEmpty {
                    attrs.removeValue(forKey: .backgroundColor)
                    attrs[.inlinePill] = pillMask.rawValue
                }
            }
            return attrs
        }
        apply(style(codeMask, sourceMode: view.sourceMode), range)
        let paraNS = result.string as NSString
        overlapping(range) { run, intersection in
            apply(styledAttributes(for: run.mask | codeMask, at: intersection.location), intersection)
            let runStyle = SourceStyleMask(rawValue: run.mask)
            if useInlinePills && runStyle.contains(.tag) && !runStyle.containsAny([.codeBlock, .fencedCode, .marker]) {
                let localStart = intersection.location - range.location
                if localStart > 0 && paraNS.character(at: localStart - 1) == 0x23 {
                    let hashDocPos = intersection.location - 1
                    let hashRange = NSRange(location: hashDocPos, length: 1)
                    let hashBlocked = marked.location == NSNotFound ? NSRange(location: 0, length: 0) : NSIntersectionRange(marked, hashRange)
                    if hashBlocked.length == 0 {
                        let localHash = NSRange(location: localStart - 1, length: 1)
                        result.removeAttribute(.backgroundColor, range: localHash)
                        result.addAttribute(.inlinePill, value: InlinePillMask.tag.rawValue, range: localHash)
                        result.addAttribute(.foregroundColor, value: InlinePillTheme.dynamicTagTextColor, range: localHash)
                    }
                }
            }
            guard runStyle.contains(.wiki) else { return }
            var lower = 0, upper = unresolved.count
            while lower < upper {
                let midpoint = (lower + upper) / 2
                if NSMaxRange(unresolved[midpoint]) <= intersection.location { lower = midpoint + 1 }
                else { upper = midpoint }
            }
            for index in lower..<unresolved.count {
                let missing = unresolved[index]
                if missing.location >= NSMaxRange(intersection) { break }
                let missingTarget = NSIntersectionRange(missing, intersection)
                apply(styledAttributes(for: run.mask | codeMask | SourceStyleMask.unresolved.rawValue, at: missingTarget.location), missingTarget)
            }
        }
        if !isMmd,
           let block = codeBlock(overlapping: range),
           block.isFenced,
           !block.isEmptyPlaceholder,
           let fullText = view.textStorage?.mutableString as NSString?,
           NSMaxRange(block.bodyRange) <= fullText.length {
            let overlap = NSIntersectionRange(range, block.bodyRange)
            if overlap.length > 0 {
                let baseCodeColor = CodeSyntaxPalette.dynamicBaseTextColor
                let baseBlocked = marked.location == NSNotFound ? NSRange(location: 0, length: 0) : NSIntersectionRange(marked, overlap)
                if baseBlocked.length == 0 {
                    result.addAttribute(.foregroundColor, value: baseCodeColor,
                                        range: NSRange(location: overlap.location - range.location, length: overlap.length))
                } else {
                    if overlap.location < baseBlocked.location {
                        result.addAttribute(.foregroundColor, value: baseCodeColor,
                                            range: NSRange(location: overlap.location - range.location, length: baseBlocked.location - overlap.location))
                    }
                    if NSMaxRange(overlap) > NSMaxRange(baseBlocked) {
                        result.addAttribute(.foregroundColor, value: baseCodeColor,
                                            range: NSRange(location: NSMaxRange(baseBlocked) - range.location, length: NSMaxRange(overlap) - NSMaxRange(baseBlocked)))
                    }
                }
                let spans = syntaxCache.spans(
                    generation: syntaxTextGeneration,
                    bodyRange: block.bodyRange,
                    language: block.language
                ) {
                    fullText.substring(with: block.bodyRange)
                }
                if !spans.isEmpty {
                    let localStart = overlap.location - block.bodyRange.location
                    let localEnd = localStart + overlap.length
                    var low = 0, high = spans.count
                    while low < high {
                        let mid = (low + high) / 2
                        if NSMaxRange(spans[mid].range) <= localStart { low = mid + 1 } else { high = mid }
                    }
                    var idx = low
                    while idx < spans.count && spans[idx].range.location < localEnd {
                        let span = spans[idx]
                        idx += 1
                        let docSpan = NSRange(location: block.bodyRange.location + span.range.location, length: span.range.length)
                        let target = NSIntersectionRange(docSpan, overlap)
                        guard target.length > 0 else { continue }
                        let color = CodeSyntaxPalette.dynamicColor(for: span.kind)
                        let blocked = marked.location == NSNotFound ? NSRange(location: 0, length: 0) : NSIntersectionRange(marked, target)
                        if blocked.length == 0 {
                            result.addAttribute(.foregroundColor, value: color,
                                                range: NSRange(location: target.location - range.location, length: target.length))
                        } else {
                            if target.location < blocked.location {
                                result.addAttribute(.foregroundColor, value: color,
                                                    range: NSRange(location: target.location - range.location, length: blocked.location - target.location))
                            }
                            if NSMaxRange(target) > NSMaxRange(blocked) {
                                result.addAttribute(.foregroundColor, value: color,
                                                    range: NSRange(location: NSMaxRange(blocked) - range.location, length: NSMaxRange(target) - NSMaxRange(blocked)))
                            }
                        }
                    }
                }
            }
        }
        if view.isReading {
            for (local, unit) in result.string.utf16.enumerated() where unit == 0xfffc {
                if let attachment = view.inlineMath[range.location + local] {
                    result.addAttribute(.attachment, value: attachment, range: NSRange(location: local, length: 1))
                }
            }
        }
        return result
    }
    func installReading(
        _ next: [SourceStyleRun],
        size: Double,
        bodyFont: String? = nil,
        codeFont: String? = nil,
        contrast: Bool = false
    ) {
        fontSize = size
        bodyFontFamily = bodyFont
        codeFontFamily = codeFont
        self.contrast = contrast
        isReading = true
        isSourceMode = false
        syntaxTextGeneration &+= 1
        cachedRotorRevision = .max; cachedRotorLength = -1; cachedRotorHeadings = []
        attributes = [:]
        sourceAttributes = [:]
        requiresFullInvalidation = true
        runs = zip(next, next.dropFirst()).allSatisfy { pair in pair.0.start <= pair.1.start }
            ? next : next.sorted { $0.start < $1.start }
    }

    /// 供无障碍标题转子复用的按修订缓存标题行列表（按文档偏移升序），避免每次跳转线性全扫 `runs`。
    func cachedHeadingRotorEntries(in storage: NSString) -> [(range: NSRange, level: Int)] {
        if cachedRotorRevision == revision && cachedRotorLength == storage.length {
            return cachedRotorHeadings
        }
        var headings: [(NSRange, Int)] = []
        overlapping(NSRange(location: 0, length: storage.length)) { run, range in
            let mask = SourceStyleMask(rawValue: run.mask)
            guard mask.hasHeading, !mask.contains(.marker) else { return }
            let line = storage.lineRange(for: range)
            if headings.last?.0 != line { headings.append((line, mask.headingLevel)) }
        }
        cachedRotorRevision = revision
        cachedRotorLength = storage.length
        cachedRotorHeadings = headings
        return headings
    }

    /// 在已排好序的 `runs` 中定位覆盖 `offset` 的连续同掩码块级范围（O(log R)），供长文局部滑窗使用。
    func contiguousMaskSpan(containing offset: Int, matching flag: SourceStyleMask) -> NSRange? {
        guard !runs.isEmpty, offset >= 0 else { return nil }
        let idx = firstRun(endingAfter: UInt64(offset))
        guard idx < runs.count else { return nil }
        let hit = runs[idx]
        guard hit.start <= UInt64(offset), SourceStyleMask(rawValue: hit.mask).contains(flag) else { return nil }
        var low = idx
        while low > 0 {
            let prev = runs[low - 1]
            let curr = runs[low]
            if prev.start + prev.length == curr.start,
               SourceStyleMask(rawValue: prev.mask).contains(flag) {
                low -= 1
            } else {
                break
            }
        }
        var high = idx
        while high + 1 < runs.count {
            let curr = runs[high]
            let next = runs[high + 1]
            if curr.start + curr.length == next.start,
               SourceStyleMask(rawValue: next.mask).contains(flag) {
                high += 1
            } else {
                break
            }
        }
        let start = Int(runs[low].start)
        let end = Int(runs[high].start + runs[high].length)
        guard end > start else { return nil }
        return NSRange(location: start, length: end - start)
    }
    func style(_ mask: UInt32, sourceMode: Bool? = nil) -> [NSAttributedString.Key: Any] {
        let useSourceMode = sourceMode ?? isSourceMode
        if useSourceMode {
            if let cached = sourceAttributes[mask] { return cached }
            var result = SourceStylePalette.attributes(for: mask, fontSize: fontSize, contrast: contrast)
            let styleMask = SourceStyleMask(rawValue: mask)
            let heading = styleMask.headingLevel
            let isCode = styleMask.containsAny(.code)
            let isItalic = styleMask.contains(.emphasis)
            let weight: NSFont.Weight
            if isCode {
                weight = .regular
            } else if heading > 0 {
                weight = (heading <= 2 || styleMask.contains(.strong)) ? .bold : .semibold
            } else if styleMask.contains(.calloutTitle) {
                weight = .semibold
            } else if styleMask.contains(.strong) {
                weight = .bold
            } else {
                weight = .regular
            }
            let resolvedFont = AppFonts.codeFont(family: codeFontFamily, size: fontSize, weight: weight, italic: isItalic)
            result[.font] = resolvedFont
            if isItalic && !AppFonts.hasItalicTrait(resolvedFont) {
                result[.obliqueness] = 0.12
            } else {
                result.removeValue(forKey: .obliqueness)
            }
            result[.paragraphStyle] = PlainTextStyling.paragraphStyle(fontSize: fontSize)
            sourceAttributes[mask] = result
            return result
        }
        if let cached = attributes[mask] { return cached }
        var result = SourceStylePalette.attributes(for: mask, fontSize: fontSize, contrast: contrast)
        let styleMask = SourceStyleMask(rawValue: mask)
        if styleMask.contains(.calloutTitle) {
            result.merge(MacTypography.calloutTitleAttributes(fontSize: fontSize, bodyFont: bodyFontFamily)) { _, title in title }
        }
        let heading = styleMask.headingLevel
        let isCode = styleMask.containsAny(.code)
        let isItalic = styleMask.contains(.emphasis)
        let resolvedSize = heading > 0 ? fontSize * MacTypography.headingScale(level: heading) : fontSize
        let weight: NSFont.Weight
        if isCode {
            weight = .regular
        } else if heading > 0 {
            weight = (heading <= 2 || styleMask.contains(.strong)) ? .bold : .semibold
        } else if styleMask.contains(.calloutTitle) {
            weight = .semibold
        } else if styleMask.contains(.strong) {
            weight = .bold
        } else {
            weight = .regular
        }
        let resolvedFont = isCode
            ? AppFonts.codeFont(family: codeFontFamily, size: resolvedSize, weight: weight, italic: isItalic)
            : AppFonts.bodyFont(family: bodyFontFamily, size: resolvedSize, weight: weight, italic: isItalic)
        result[.font] = resolvedFont
        if isItalic && !AppFonts.hasItalicTrait(resolvedFont) {
            result[.obliqueness] = 0.12
        } else {
            result.removeValue(forKey: .obliqueness)
        }
        result[.paragraphStyle] = MacTypography.paragraphStyle(for: mask, fontSize: fontSize)
        attributes[mask] = result
        return result
    }
}

/// 1–5 MB 大文档编辑热路径共用有界局部窗口提取器（服务 `scheduleFormatContextRefresh` 与 `LinkCompletion`）：
/// 仅在主线程从 `NSString` 切取选区/光标附近有界行/块对齐片段（严格 `< 32 KB`），结合 `SourceStyling` 已知围栏/注释/Frontmatter/图表块状态，
/// 保证传入 Rust FFI 的局部窗口与全文解析语义一致且避免主线程拷贝整篇数 MB 字符串。
@MainActor
enum BoundedMarkdownContextWindow {
    static let defaultMaxWindowLength = 24 * 1024

    struct Extracted {
        let text: String
        let localRange: NSRange
        let usedBoundedWindow: Bool
    }

    static func extract(
        from storage: NSString,
        targetRange: NSRange,
        styling: SourceStyling?,
        editingTypography: EditingTypography,
        diagramRanges: [NSRange] = [],
        mathBlockRanges: [NSRange] = [],
        maxWindowLength: Int = defaultMaxWindowLength
    ) -> Extracted {
        let totalLength = storage.length
        let clampedStart = min(max(0, targetRange.location), totalLength)
        let clampedEnd = min(max(clampedStart, NSMaxRange(targetRange)), totalLength)
        let clampedTarget = NSRange(location: clampedStart, length: clampedEnd - clampedStart)

        guard totalLength > maxWindowLength else {
            return Extracted(text: storage as String, localRange: clampedTarget, usedBoundedWindow: false)
        }

        let probeOffset = clampedTarget.location < totalLength ? clampedTarget.location : max(0, totalLength - 1)
        let probeMask = styling.map { SourceStyleMask(rawValue: $0.mask(at: probeOffset)) } ?? []

        // 1. Frontmatter：若选区位于文档头部 YAML 属性区，优先整块提取；超大时合成为有界 `---` 块。
        if probeMask.contains(.frontmatter)
            || editingTypography.blocks.contains(where: { $0.properties != nil && NSLocationInRange(probeOffset, $0.range) }) {
            let fmSpan = editingTypography.blocks.first(where: { $0.properties != nil && NSLocationInRange(probeOffset, $0.range) })?.range
                ?? styling?.contiguousMaskSpan(containing: probeOffset, matching: .frontmatter)
            if let fmSpan, fmSpan.location == 0, NSMaxRange(fmSpan) <= totalLength {
                if fmSpan.length <= maxWindowLength {
                    return Extracted(
                        text: storage.substring(with: fmSpan),
                        localRange: clampedTarget,
                        usedBoundedWindow: true
                    )
                }
                return syntheticWrappedWindow(
                    from: storage,
                    target: clampedTarget,
                    prefix: "---\n",
                    suffix: "\n---\n",
                    maxWindowLength: maxWindowLength
                )
            }
        }

        // 2. 围栏代码块与 Mermaid 图块：整块 <= 上限直接切片；超大块保留开闭围栏 + 光标附近有界行窗口。
        let containerRange: NSRange? = {
            if let diag = diagramRanges.first(where: { NSLocationInRange(probeOffset, $0) }) {
                return diag
            }
            if let block = styling?.codeBlock(containing: probeOffset)?.range {
                return block
            }
            if probeMask.contains(.fencedCode),
               let span = styling?.contiguousMaskSpan(containing: probeOffset, matching: .fencedCode) {
                return span
            }
            return nil
        }()

        if let containerRange, containerRange.location >= 0, NSMaxRange(containerRange) <= totalLength {
            let alignedStart = storage.lineRange(for: NSRange(location: containerRange.location, length: 0)).location
            let lastInContainer = max(containerRange.location, NSMaxRange(containerRange) - 1)
            let alignedEnd = NSMaxRange(storage.lineRange(for: NSRange(location: lastInContainer, length: 0)))
            let aligned = NSRange(location: alignedStart, length: max(0, alignedEnd - alignedStart))
            if aligned.length <= maxWindowLength,
               clampedTarget.location >= aligned.location,
               NSMaxRange(clampedTarget) <= NSMaxRange(aligned) {
                let local = NSRange(location: clampedTarget.location - aligned.location, length: clampedTarget.length)
                return Extracted(text: storage.substring(with: aligned), localRange: local, usedBoundedWindow: true)
            }
            let openLineRange = storage.lineRange(for: NSRange(location: aligned.location, length: 0))
            var openLine = storage.substring(with: openLineRange)
            if !openLine.hasSuffix("\n") && !openLine.hasSuffix("\r") { openLine.append("\n") }
            let openInfo = CodeSyntaxHighlighter.parseOpeningFence(line: openLine)
            let fenceChar: Character = openInfo?.fenceChar == 0x7E ? "~" : "`"
            let fenceCount = max(3, openInfo?.fenceCount ?? 3)
            let closingFence = "\n" + String(repeating: fenceChar, count: fenceCount) + "\n"
            return syntheticWrappedWindow(
                from: storage,
                target: clampedTarget,
                prefix: openLine,
                suffix: closingFence,
                maxWindowLength: maxWindowLength,
                clampBounds: aligned
            )
        }

        // 3. 多行公式块 (`$$`) 或注释块 (`<!-- ... -->` / `%% ... %%`)。
        if probeMask.contains(.comment),
           let span = styling?.contiguousMaskSpan(containing: probeOffset, matching: .comment) {
            let alignedStart = storage.lineRange(for: NSRange(location: span.location, length: 0)).location
            let alignedEnd = NSMaxRange(storage.lineRange(for: NSRange(location: max(span.location, NSMaxRange(span) - 1), length: 0)))
            let aligned = NSRange(location: alignedStart, length: max(0, alignedEnd - alignedStart))
            if aligned.length <= maxWindowLength,
               clampedTarget.location >= aligned.location,
               NSMaxRange(clampedTarget) <= NSMaxRange(aligned) {
                let local = NSRange(location: clampedTarget.location - aligned.location, length: clampedTarget.length)
                return Extracted(text: storage.substring(with: aligned), localRange: local, usedBoundedWindow: true)
            }
            return syntheticWrappedWindow(
                from: storage,
                target: clampedTarget,
                prefix: "<!--\n",
                suffix: "\n-->\n",
                maxWindowLength: maxWindowLength
            )
        }

        if let mathRange = mathBlockRanges.first(where: { NSLocationInRange(probeOffset, $0) }),
           mathRange.location >= 0, NSMaxRange(mathRange) <= totalLength {
            let alignedStart = storage.lineRange(for: NSRange(location: mathRange.location, length: 0)).location
            let alignedEnd = NSMaxRange(storage.lineRange(for: NSRange(location: max(mathRange.location, NSMaxRange(mathRange) - 1), length: 0)))
            let aligned = NSRange(location: alignedStart, length: max(0, alignedEnd - alignedStart))
            if aligned.length <= maxWindowLength,
               clampedTarget.location >= aligned.location,
               NSMaxRange(clampedTarget) <= NSMaxRange(aligned) {
                let local = NSRange(location: clampedTarget.location - aligned.location, length: clampedTarget.length)
                return Extracted(text: storage.substring(with: aligned), localRange: local, usedBoundedWindow: true)
            }
            return syntheticWrappedWindow(
                from: storage,
                target: clampedTarget,
                prefix: "$$\n",
                suffix: "\n$$\n",
                maxWindowLength: maxWindowLength,
                clampBounds: aligned
            )
        }

        // 4. 常规段落 / 标题 / 列表 / 引用 / Callout / 表格：按行向外安全扩展，遇围栏/属性/注释块即止步。
        let coreRange = storage.lineRange(for: clampedTarget)
        if coreRange.length > maxWindowLength - 16 {
            return singleLineBoundedSlice(
                from: storage,
                lineRange: coreRange,
                target: clampedTarget,
                maxWindowLength: maxWindowLength
            )
        }

        let halfBudget = max(512, (maxWindowLength - coreRange.length - 16) / 2)
        let stopMask: SourceStyleMask = [.fencedCode, .frontmatter, .comment]
        let hasRuns = styling?.runs.isEmpty == false

        func isStopLine(_ lineRange: NSRange) -> Bool {
            if hasRuns, let styling {
                var mask = SourceStyleMask()
                styling.overlapping(lineRange) { run, _ in
                    mask.formUnion(SourceStyleMask(rawValue: run.mask))
                }
                if !mask.intersection(stopMask).isEmpty { return true }
            } else {
                let raw = storage.substring(with: lineRange)
                let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                if trimmed.hasPrefix("```") || trimmed.hasPrefix("~~~") || trimmed.hasPrefix("$$") {
                    return true
                }
            }
            return false
        }

        func isBlankLine(_ lineRange: NSRange) -> Bool {
            var pos = lineRange.location
            let end = NSMaxRange(lineRange)
            while pos < end {
                let ch = storage.character(at: pos)
                if ch != 0x20 && ch != 0x09 && ch != 0x0A && ch != 0x0D { return false }
                pos += 1
            }
            return true
        }

        var windowStart = coreRange.location
        var backwardLines = 0
        var sawBlankBackward = false
        while windowStart > 0 && (coreRange.location - windowStart) < halfBudget && backwardLines < 96 {
            let prevLine = storage.lineRange(for: NSRange(location: windowStart - 1, length: 0))
            guard prevLine.location < windowStart else { break }
            if isStopLine(prevLine) { break }
            if (coreRange.location - prevLine.location) > halfBudget { break }
            let blank = isBlankLine(prevLine)
            if blank && sawBlankBackward && backwardLines >= 4 { break }
            if blank { sawBlankBackward = true }
            windowStart = prevLine.location
            backwardLines += 1
        }

        var windowEnd = NSMaxRange(coreRange)
        var forwardLines = 0
        var sawBlankForward = false
        while windowEnd < totalLength && (windowEnd - NSMaxRange(coreRange)) < halfBudget && forwardLines < 96 {
            let nextLine = storage.lineRange(for: NSRange(location: windowEnd, length: 0))
            guard NSMaxRange(nextLine) > windowEnd else { break }
            if isStopLine(nextLine) { break }
            if (NSMaxRange(nextLine) - NSMaxRange(coreRange)) > halfBudget { break }
            let blank = isBlankLine(nextLine)
            if blank && sawBlankForward && forwardLines >= 4 { break }
            if blank { sawBlankForward = true }
            windowEnd = NSMaxRange(nextLine)
            forwardLines += 1
        }

        let sliceRange = NSRange(location: windowStart, length: max(0, windowEnd - windowStart))
        var slice = storage.substring(with: sliceRange)
        var localStart = clampedTarget.location - sliceRange.location
        // 中段切片若恰好以 `---` 或 `...` 开头，补前导换行防止被误判为文档头部 YAML Frontmatter。
        if sliceRange.location > 0 && (slice.hasPrefix("---") || slice.hasPrefix("...")) {
            slice = "\n" + slice
            localStart += 1
        }
        return Extracted(
            text: slice,
            localRange: NSRange(location: localStart, length: clampedTarget.length),
            usedBoundedWindow: true
        )
    }

    private static func singleLineBoundedSlice(
        from storage: NSString,
        lineRange: NSRange,
        target: NSRange,
        maxWindowLength: Int
    ) -> Extracted {
        let budget = max(256, maxWindowLength - 16)
        let lineEnd = NSMaxRange(lineRange)
        var sliceStart: Int
        var sliceEnd: Int
        if target.length >= budget {
            sliceStart = target.location
            sliceEnd = min(lineEnd, sliceStart + budget)
        } else {
            let spare = budget - target.length
            sliceStart = max(lineRange.location, target.location - spare / 2)
            sliceEnd = min(lineEnd, sliceStart + budget)
            sliceStart = max(lineRange.location, sliceEnd - budget)
        }
        // 对齐 UTF-16 代理对边界，避免切裂表情或增补平面字符。
        if sliceStart > lineRange.location && sliceStart < lineEnd {
            let unit = storage.character(at: sliceStart)
            if unit >= 0xDC00 && unit <= 0xDFFF { sliceStart -= 1 }
        }
        if sliceEnd > sliceStart && sliceEnd < lineEnd {
            let unit = storage.character(at: sliceEnd)
            if unit >= 0xDC00 && unit <= 0xDFFF { sliceEnd -= 1 }
        }
        let sliceRange = NSRange(location: sliceStart, length: max(0, sliceEnd - sliceStart))
        var text = storage.substring(with: sliceRange)
        var localStart = max(0, target.location - sliceStart)
        let localEnd = min(sliceRange.length, max(localStart, NSMaxRange(target) - sliceStart))
        if sliceStart > 0 && (text.hasPrefix("---") || text.hasPrefix("...")) {
            text = "\n" + text
            localStart += 1
        }
        return Extracted(
            text: text,
            localRange: NSRange(location: localStart, length: max(0, localEnd - localStart)),
            usedBoundedWindow: true
        )
    }

    private static func syntheticWrappedWindow(
        from storage: NSString,
        target: NSRange,
        prefix: String,
        suffix: String,
        maxWindowLength: Int,
        clampBounds: NSRange? = nil
    ) -> Extracted {
        let prefixLen = (prefix as NSString).length
        let suffixLen = (suffix as NSString).length
        let innerBudget = max(256, maxWindowLength - prefixLen - suffixLen)
        let bounds = clampBounds ?? NSRange(location: 0, length: storage.length)
        let innerStart = max(bounds.location, target.location - innerBudget / 2)
        let innerEnd = min(NSMaxRange(bounds), innerStart + innerBudget)
        let clampedStart = max(bounds.location, innerEnd - innerBudget)
        let core = storage.lineRange(for: NSRange(
            location: min(max(clampedStart, target.location), max(bounds.location, NSMaxRange(bounds) - 1)),
            length: 0
        ))
        let sliceRange: NSRange
        if core.length <= innerBudget {
            var s = max(bounds.location, core.location)
            var e = min(NSMaxRange(bounds), NSMaxRange(core))
            while s > clampedStart {
                let prev = storage.lineRange(for: NSRange(location: s - 1, length: 0))
                if prev.location < bounds.location || (e - prev.location) > innerBudget || prev.location >= s { break }
                s = prev.location
            }
            while e < innerEnd && e < NSMaxRange(bounds) {
                let next = storage.lineRange(for: NSRange(location: e, length: 0))
                let nextEnd = min(NSMaxRange(bounds), NSMaxRange(next))
                if nextEnd <= e || (nextEnd - s) > innerBudget { break }
                e = nextEnd
            }
            sliceRange = NSRange(location: s, length: max(0, e - s))
        } else {
            var s = max(bounds.location, target.location - innerBudget / 2)
            var e = min(NSMaxRange(bounds), s + innerBudget)
            s = max(bounds.location, e - innerBudget)
            if s > bounds.location && s < NSMaxRange(bounds) {
                let u = storage.character(at: s)
                if u >= 0xDC00 && u <= 0xDFFF { s -= 1 }
            }
            if e > s && e < NSMaxRange(bounds) {
                let u = storage.character(at: e)
                if u >= 0xDC00 && u <= 0xDFFF { e -= 1 }
            }
            sliceRange = NSRange(location: s, length: max(0, e - s))
        }
        let innerText = storage.substring(with: sliceRange)
        let combined = prefix + innerText + suffix
        let clampedLocalStart = min(sliceRange.length, max(0, target.location - sliceRange.location))
        let clampedLocalEnd = min(sliceRange.length, max(clampedLocalStart, NSMaxRange(target) - sliceRange.location))
        return Extracted(
            text: combined,
            localRange: NSRange(location: prefixLen + clampedLocalStart, length: clampedLocalEnd - clampedLocalStart),
            usedBoundedWindow: true
        )
    }
}
