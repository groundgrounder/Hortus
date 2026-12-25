import AppKit
import Foundation
import HortusApple
import HortusCore

/// 空围栏代码块在阅读态注入的占位段落描述符（正文阅读、内嵌笔记与 Agent 消息共用）。
struct ReadingInjectedCodePlaceholder: Sendable {
    let rawLocal: Int
    var projectedLocal: Int
    let length: Int
    let sourceRange: Range<Int>
    let bodySourceStart: Int
    let mask: SourceStyleMask
    let language: String?
    let fenceChar: UInt16
    let fenceCount: Int
    let isTopLevel: Bool
}

/// 阅读态代码块原文与显示区间映射，用于点击顶栏与双击正文定位。
struct ReadingCodeSourceRange: Sendable {
    let displayBody: NSRange
    let sourceBody: NSRange
    let isFenced: Bool
}

/// 统一消费阅读块、围栏代码卡与 Callout 卡片描述的共享只读装配辅助（消除 `ReadingText`、`EmbeddedReadingView`、`AgentMarkdownContentView` 重复扫描器）。
enum ReadingBlockHelpers {
    struct RunProjection {
        let start: UInt64
        let length: UInt64
        let sourceStart: UInt64
        let sourceLength: UInt64
        let mask: UInt32
    }

    struct CalloutTitleAnchor {
        let rawRange: Range<Int>
        let kind: CalloutKind
        let omittedLocal: Range<Int>
        let formattedDefaultTitle: (localStart: Int, replacement: String)?
    }

    /// 检测单个阅读块中投影正文为空的已闭合非 Mermaid 围栏代码块，供注入空围栏代码卡占位。
    nonisolated static func detectEmptyFencedCodeBlocks(
        in sourceText: NSString,
        blockSourceStart: Int,
        blockSourceLength: Int,
        blockDisplayLength: Int,
        runs: [RunProjection]
    ) -> [ReadingInjectedCodePlaceholder] {
        let blockStart = blockSourceStart
        let blockEnd = min(sourceText.length, blockSourceStart + blockSourceLength)
        guard blockEnd > blockStart else { return [] }
        let searchRange = NSRange(location: blockStart, length: blockEnd - blockStart)
        let hasBackticks = sourceText.range(of: "```", options: [], range: searchRange).location != NSNotFound
        let hasTildes = sourceText.range(of: "~~~", options: [], range: searchRange).location != NSNotFound
        guard hasBackticks || hasTildes else { return [] }

        var results: [ReadingInjectedCodePlaceholder] = []
        var cursor = blockStart
        var inHtmlComment = false
        var inPercentComment = false

        while cursor < blockEnd {
            let lineRange = sourceText.lineRange(for: NSRange(location: cursor, length: 0))
            let lineEnd = min(NSMaxRange(lineRange), blockEnd)
            guard lineEnd > cursor else { break }
            let rawLine = sourceText.substring(with: NSRange(location: lineRange.location, length: lineEnd - lineRange.location))

            if inHtmlComment {
                if rawLine.contains("-->") { inHtmlComment = false }
                cursor = lineEnd
                continue
            }
            if inPercentComment {
                if rawLine.contains("%%") { inPercentComment = false }
                cursor = lineEnd
                continue
            }
            let trimmed = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.hasPrefix("<!--") {
                if !trimmed.contains("-->") { inHtmlComment = true }
                cursor = lineEnd
                continue
            }
            if trimmed.hasPrefix("%%") {
                let afterOpen = trimmed.dropFirst(2)
                if !afterOpen.contains("%%") { inPercentComment = true }
                cursor = lineEnd
                continue
            }

            guard let openInfo = CodeSyntaxHighlighter.parseOpeningFence(line: rawLine),
                  let fenceLocal = CodeSyntaxHighlighter.openingFenceOffset(in: rawLine) else {
                cursor = lineEnd
                continue
            }
            let fenceStart = lineRange.location + fenceLocal

            var closeCursor = lineEnd
            var matchedClose: NSRange?
            while closeCursor < blockEnd {
                let closeRange = sourceText.lineRange(for: NSRange(location: closeCursor, length: 0))
                let closeEnd = min(NSMaxRange(closeRange), blockEnd)
                guard closeEnd > closeCursor else { break }
                let closeRaw = sourceText.substring(with: NSRange(location: closeRange.location, length: closeEnd - closeRange.location))
                if CodeSyntaxHighlighter.parseClosingFence(
                    line: closeRaw,
                    fenceChar: openInfo.fenceChar,
                    minCount: openInfo.fenceCount
                ) != nil {
                    matchedClose = NSRange(location: closeRange.location, length: closeEnd - closeRange.location)
                    break
                }
                closeCursor = closeEnd
            }

            guard let closeRange = matchedClose else {
                cursor = lineEnd
                continue
            }
            let closeEnd = NSMaxRange(closeRange)
            cursor = closeEnd

            guard openInfo.language?.lowercased() != "mermaid" else { continue }
            var hasVisibleRunInFence = false
            var rawLocal = blockDisplayLength
            var foundAfter = false
            for run in runs {
                let rStart = blockStart + Int(run.sourceStart)
                let rEnd = rStart + Int(run.sourceLength)
                if rEnd > fenceStart && rStart < closeEnd {
                    hasVisibleRunInFence = true
                    break
                }
                if !foundAfter && rStart >= closeEnd {
                    rawLocal = Int(run.start)
                    foundAfter = true
                }
            }
            guard !hasVisibleRunInFence else { continue }

            var mask: SourceStyleMask = [.codeBlock, .fencedCode]
            let leadingQuote = rawLine.drop { $0 == " " || $0 == "\t" }.first == ">"
            if leadingQuote {
                mask.insert(.quote)
            }
            results.append(ReadingInjectedCodePlaceholder(
                rawLocal: rawLocal,
                projectedLocal: rawLocal,
                length: 2,
                sourceRange: lineRange.location..<closeEnd,
                bodySourceStart: lineEnd,
                mask: mask,
                language: openInfo.language,
                fenceChar: openInfo.fenceChar,
                fenceCount: openInfo.fenceCount,
                isTopLevel: openInfo.isTopLevel
            ))
        }
        return results
    }

    /// 识别阅读块中的 Callout 标题前缀（`"{kind} ·"`），返回要裁除的前缀偏移与结构化类型。
    nonisolated static func inspectCalloutTitleRun(
        run: RunProjection,
        blockDisplayStart: Int,
        blockSourceStart: Int,
        rawDisplayText: NSString,
        sourceText: NSString
    ) -> CalloutTitleAnchor? {
        let runStyle = SourceStyleMask(rawValue: run.mask)
        guard runStyle.contains([.callout, .strong]) else { return nil }
        let local = Int(run.start)
        let start = blockDisplayStart + local
        let length = Int(run.length)
        let end = start + length
        guard start >= 0, end <= rawDisplayText.length, length >= 2 else { return nil }
        let prefix = rawDisplayText.substring(with: NSRange(location: start, length: length))
        guard prefix.hasSuffix(" ·") else { return nil }
        let lineEnd = NSMaxRange(rawDisplayText.lineRange(for: NSRange(location: start, length: 0)))
        var title = end
        while title < lineEnd, [0x20, 0x09].contains(rawDisplayText.character(at: title)) { title += 1 }
        let custom = title < lineEnd && ![0x0A, 0x0D].contains(rawDisplayText.character(at: title))
        let omittedLocal: Range<Int> = custom
            ? local..<(title - blockDisplayStart)
            : (local + length - 2)..<(title - blockDisplayStart)
        let titleStart = custom ? title : start
        let type = String(prefix.dropLast(2))
        let calloutKind: CalloutKind = {
            let srcStart = blockSourceStart + Int(run.sourceStart)
            if srcStart >= 0 && srcStart < sourceText.length {
                let srcLine = sourceText.substring(with: sourceText.lineRange(for: NSRange(location: srcStart, length: 0)))
                if let extracted = CalloutKind.extractRawType(from: srcLine) {
                    return CalloutKind.from(rawType: extracted)
                }
            }
            return CalloutKind.from(rawType: type)
        }()
        var formattedDefault: (localStart: Int, replacement: String)?
        if !custom {
            let formatted = MacTextUtilities.formatCalloutTitle(type)
            if formatted.utf16.count == type.utf16.count && formatted != type {
                formattedDefault = (localStart: local, replacement: formatted)
            }
        }
        let titleRange = (titleStart - blockDisplayStart)..<(lineEnd - blockDisplayStart)
        return CalloutTitleAnchor(
            rawRange: titleRange,
            kind: calloutKind,
            omittedLocal: omittedLocal,
            formattedDefaultTitle: formattedDefault
        )
    }

    /// 构造单个非图阅读块中的代码块描述符（含非空代码块与空围栏占位卡片）及可选原文映射。
    nonisolated static func extractCodeBlocks(
        blockSourceStart: Int,
        blockSourceLength: Int,
        blockDisplayStart: Int,
        blockDisplayLength: Int,
        runs: [RunProjection],
        sourceText: NSString,
        omittedOffsets: [Int],
        placeholders: [ReadingInjectedCodePlaceholder],
        labelDelta: Int
    ) -> (descriptors: [CodeBlockDescriptor], sourceRanges: [ReadingCodeSourceRange]) {
        guard blockDisplayLength > 0 else { return ([], []) }
        var found: [CodeBlockDescriptor] = []
        var sourceRanges: [ReadingCodeSourceRange] = []

        var runIdx = 0
        while runIdx < runs.count {
            let firstRun = runs[runIdx]
            guard SourceStyleMask(rawValue: firstRun.mask).contains(.codeBlock) else {
                runIdx += 1
                continue
            }
            let runSourceStart = blockSourceStart + Int(firstRun.sourceStart)
            let openLine = CodeSyntaxHighlighter.findOpeningFenceLine(
                in: sourceText,
                blockStart: blockSourceStart,
                bodyStart: runSourceStart
            )
            let openInfo = openLine.flatMap { CodeSyntaxHighlighter.parseOpeningFence(line: $0.line) }
            var groupEnd = runIdx + 1
            var prevRunSourceEnd = min(sourceText.length, blockSourceStart + Int(firstRun.sourceStart + firstRun.sourceLength))
            while groupEnd < runs.count,
                  SourceStyleMask(rawValue: runs[groupEnd].mask).contains(.codeBlock) {
                let currRun = runs[groupEnd]
                let currRunSourceStart = min(sourceText.length, blockSourceStart + Int(currRun.sourceStart))
                if let openInfo, currRunSourceStart > prevRunSourceEnd {
                    let gap = sourceText.substring(with: NSRange(
                        location: prevRunSourceEnd,
                        length: currRunSourceStart - prevRunSourceEnd
                    ))
                    if CodeSyntaxHighlighter.containsClosingFence(
                        in: gap,
                        fenceChar: openInfo.fenceChar,
                        minCount: openInfo.fenceCount
                    ) {
                        break
                    }
                }
                prevRunSourceEnd = max(
                    prevRunSourceEnd,
                    min(sourceText.length, blockSourceStart + Int(currRun.sourceStart + currRun.sourceLength))
                )
                groupEnd += 1
            }
            runIdx = groupEnd

            let lastRun = runs[groupEnd - 1]
            let rawStart = Int(firstRun.start)
            let rawEnd = Int(lastRun.start + lastRun.length)
            let removedBeforeStart = omittedOffsets.filter { $0 < rawStart }.count
            let removedBeforeEnd = omittedOffsets.filter { $0 < rawEnd }.count
            let addedBeforeStart = placeholders.filter { $0.rawLocal <= rawStart }.reduce(0) { $0 + $1.length }
            let addedBeforeEnd = placeholders.filter { $0.rawLocal < rawEnd }.reduce(0) { $0 + $1.length }
            let dispLocalStart = rawStart - removedBeforeStart + addedBeforeStart + (rawStart > 0 ? labelDelta : 0)
            let dispLocalEnd = rawEnd - removedBeforeEnd + addedBeforeEnd + (rawEnd > 0 ? labelDelta : 0)
            guard dispLocalEnd > dispLocalStart else { continue }
            let dispRange = NSRange(location: blockDisplayStart + dispLocalStart, length: dispLocalEnd - dispLocalStart)
            let runSourceEnd = min(sourceText.length, blockSourceStart + Int(lastRun.sourceStart + lastRun.sourceLength))

            if let openLine, let openInfo {
                let openRange = sourceText.lineRange(for: NSRange(location: openLine.offset, length: 0))
                let bodyStart = min(sourceText.length, NSMaxRange(openRange))
                let blockSourceEnd = min(sourceText.length, blockSourceStart + blockSourceLength)
                var closingStart = min(blockSourceEnd, max(bodyStart, runSourceEnd))
                var cursor = bodyStart
                while cursor < blockSourceEnd {
                    let lineRange = sourceText.lineRange(for: NSRange(location: cursor, length: 0))
                    let raw = sourceText.substring(with: lineRange)
                    if CodeSyntaxHighlighter.parseClosingFence(
                        line: raw,
                        fenceChar: openInfo.fenceChar,
                        minCount: openInfo.fenceCount
                    ) != nil {
                        closingStart = lineRange.location
                        break
                    }
                    let nextCursor = NSMaxRange(lineRange)
                    if nextCursor <= cursor { break }
                    cursor = nextCursor
                }
                let sourceBody = NSRange(location: min(bodyStart, closingStart), length: max(0, closingStart - bodyStart))
                sourceRanges.append(ReadingCodeSourceRange(displayBody: dispRange, sourceBody: sourceBody, isFenced: true))
            } else {
                sourceRanges.append(ReadingCodeSourceRange(
                    displayBody: dispRange,
                    sourceBody: NSRange(location: runSourceStart, length: max(0, runSourceEnd - runSourceStart)),
                    isFenced: false
                ))
            }
            found.append(CodeBlockDescriptor(
                range: dispRange,
                openingLine: NSRange(location: dispRange.location, length: 0),
                closingLine: NSRange(location: NSMaxRange(dispRange), length: 0),
                bodyRange: dispRange,
                language: openInfo?.language,
                fenceChar: openInfo?.fenceChar ?? 0,
                fenceCount: openInfo?.fenceCount ?? 0,
                isFenced: openInfo != nil,
                isTopLevel: openInfo?.isTopLevel ?? false
            ))
        }

        for placeholder in placeholders {
            let dispRange = NSRange(
                location: blockDisplayStart + placeholder.projectedLocal,
                length: placeholder.length
            )
            sourceRanges.append(ReadingCodeSourceRange(
                displayBody: dispRange,
                sourceBody: NSRange(location: placeholder.bodySourceStart, length: 0),
                isFenced: true
            ))
            found.append(CodeBlockDescriptor(
                range: dispRange,
                openingLine: NSRange(location: dispRange.location, length: 0),
                closingLine: NSRange(location: NSMaxRange(dispRange), length: 0),
                bodyRange: dispRange,
                language: placeholder.language,
                fenceChar: placeholder.fenceChar,
                fenceCount: placeholder.fenceCount,
                isFenced: true,
                isTopLevel: placeholder.isTopLevel,
                isEmptyPlaceholder: true
            ))
        }
        return (found, sourceRanges)
    }

    /// 按 Callout 标题锚点与已安装的语义样式流构造连续 `CalloutBlockDescriptor` 列表。
    @MainActor
    static func buildCalloutDescriptors(
        displayedText: String,
        displayRanges: [NSRange],
        calloutTitleKinds: [Int: [(rawRange: Range<Int>, kind: CalloutKind)]],
        omittedOffsets: [Int: [Int]],
        insertedPlaceholders: [Int: [ReadingInjectedCodePlaceholder]],
        labelDeltas: [Int],
        styling: SourceStyling
    ) -> [CalloutBlockDescriptor] {
        guard !calloutTitleKinds.isEmpty else { return [] }
        let dispNS = displayedText as NSString
        var titleAnchors: [(titleLine: NSRange, kind: CalloutKind)] = []
        for (index, entries) in calloutTitleKinds {
            guard index < displayRanges.count else { continue }
            let blockDisplayStart = displayRanges[index].location
            let omitted = omittedOffsets[index] ?? []
            let placeholders = insertedPlaceholders[index] ?? []
            let labelDelta = index < labelDeltas.count ? labelDeltas[index] : 0
            for entry in entries {
                let rawStart = entry.rawRange.lowerBound
                let removedBefore = omitted.filter { $0 < rawStart }.count
                let addedBefore = placeholders.filter { $0.rawLocal <= rawStart }.reduce(0) { $0 + $1.length }
                let projStart = blockDisplayStart + rawStart - removedBefore + addedBefore + (rawStart > 0 ? labelDelta : 0)
                guard projStart >= 0, projStart < dispNS.length else { continue }
                let titleLine = dispNS.lineRange(for: NSRange(location: projStart, length: 0))
                titleAnchors.append((titleLine: titleLine, kind: entry.kind))
            }
        }
        titleAnchors.sort { $0.titleLine.location < $1.titleLine.location }
        let titleStarts = Set(titleAnchors.map(\.titleLine.location))
        var descriptors: [CalloutBlockDescriptor] = []
        descriptors.reserveCapacity(titleAnchors.count)
        for anchor in titleAnchors {
            var blockEnd = NSMaxRange(anchor.titleLine)
            while blockEnd < dispNS.length {
                if titleStarts.contains(blockEnd) { break }
                let nextLine = dispNS.lineRange(for: NSRange(location: blockEnd, length: 0))
                guard NSMaxRange(nextLine) > blockEnd else { break }
                var lineMask = SourceStyleMask()
                styling.overlapping(nextLine) { run, _ in lineMask.formUnion(SourceStyleMask(rawValue: run.mask)) }
                guard lineMask.containsAny(.quoteOrCallout) else { break }
                blockEnd = NSMaxRange(nextLine)
            }
            descriptors.append(CalloutBlockDescriptor(
                range: NSRange(location: anchor.titleLine.location, length: blockEnd - anchor.titleLine.location),
                titleLine: anchor.titleLine,
                kind: anchor.kind
            ))
        }
        return descriptors
    }
}

/// 统一消费 `EmbedContentInfo` 的只读块装配产物：覆盖内嵌笔记卡片与 Agent 完成态富文本消息。
struct InlineReadingAssembly {
    let displayText: String
    let displayLength: Int
    let runs: [SourceStyleRun]
    let codeBlocks: [CodeBlockDescriptor]
    let calloutTitleKinds: [Int: [(rawRange: Range<Int>, kind: CalloutKind)]]
    let displayRanges: [NSRange]
    let fallbackBlocks: Set<Int>
    let diagrams: [NoteDiagram]
    let omittedOffsets: [Int: [Int]]
    let insertedPlaceholders: [Int: [ReadingInjectedCodePlaceholder]]
    let labelDeltas: [Int]

    /// 一次性装配显示文本、属性条/回退块/空围栏/Callout 位移与全部语义样式流。
    @MainActor
    static func assemble(
        info: EmbedContentInfo,
        preparedDiagrams: [NoteDiagram],
        markUnresolvedWikiLinks: Bool = true
    ) -> InlineReadingAssembly {
        let source = info.content as NSString
        let rawDisplay = info.text as NSString
        let display = NSMutableString(string: info.text)
        let hasProperties: Bool = {
            guard info.text.hasPrefix("\u{e000}"),
                  let firstBlock = info.blocks.first,
                  firstBlock.displayStart == 0,
                  let firstRun = firstBlock.runs.first else { return false }
            return firstRun.start == 0 && SourceStyleMask(rawValue: firstRun.mask).contains(.frontmatter)
        }()

        let unresolvedStarts: [Range<Int>] = markUnresolvedWikiLinks
            ? info.links.compactMap {
                guard !$0.inDiagram, !$0.attachment, $0.resolvedPath == nil else { return nil }
                let start = Int($0.startUtf16)
                return start..<(start + Int($0.lengthUtf16))
            }.sorted { $0.lowerBound < $1.lowerBound }
            : []

        var diagramByOrdinal: [UInt32: NoteDiagram] = [:]
        diagramByOrdinal.reserveCapacity(preparedDiagrams.count)
        for diagram in preparedDiagrams {
            diagramByOrdinal[diagram.ordinal] = diagram
        }

        var displayRanges: [NSRange] = []
        displayRanges.reserveCapacity(info.blocks.count)
        var fallbackBlocks = Set<Int>()
        var diagrams: [NoteDiagram] = []
        var omittedOffsets: [Int: [Int]] = [:]
        var insertedPlaceholders: [Int: [ReadingInjectedCodePlaceholder]] = [:]
        var labelDeltas = [Int](repeating: 0, count: info.blocks.count)
        var calloutTitles: [Int: [Range<Int>]] = [:]
        var calloutTitleKinds: [Int: [(rawRange: Range<Int>, kind: CalloutKind)]] = [:]
        var blockProjections: [[ReadingBlockHelpers.RunProjection]] = []
        blockProjections.reserveCapacity(info.blocks.count)

        var ordinal: UInt32 = 0
        var shift = 0

        for (index, block) in info.blocks.enumerated() {
            let projections = block.runs.map {
                ReadingBlockHelpers.RunProjection(
                    start: $0.start,
                    length: $0.length,
                    sourceStart: $0.sourceStartUtf16,
                    sourceLength: $0.sourceLengthUtf16,
                    mask: $0.mask
                )
            }
            blockProjections.append(projections)

            let originalLength = Int(block.displayLength)
            let displayStart = Int(block.displayStart) + shift
            let original = NSRange(location: displayStart, length: originalLength)
            var range = original

            if block.diagram {
                ordinal += 1
                if var diagram = diagramByOrdinal[ordinal], diagram.prepared != nil {
                    diagram.range = range
                    diagram.tailStart = range.location
                    diagrams.append(diagram)
                } else if NSMaxRange(original) <= display.length {
                    let sourceRange = NSRange(
                        location: Int(block.sourceStartUtf16),
                        length: Int(block.sourceLengthUtf16)
                    )
                    let replacement = NSMaxRange(sourceRange) <= source.length
                        ? source.substring(with: sourceRange)
                        : ""
                    display.replaceCharacters(in: original, with: replacement)
                    range.length = (replacement as NSString).length
                    fallbackBlocks.insert(index)
                }
            } else if hasProperties && block.displayStart == 0 && original.location < display.length {
                let label = L10n.string("Properties")
                let labelDelta = (label as NSString).length - 1
                labelDeltas[index] = labelDelta
                display.replaceCharacters(in: NSRange(location: original.location, length: 1), with: label)
                range.length = originalLength + labelDelta
            } else {
                var removedLocal: [Int] = []
                for run in projections {
                    if let anchor = ReadingBlockHelpers.inspectCalloutTitleRun(
                        run: run,
                        blockDisplayStart: Int(block.displayStart),
                        blockSourceStart: Int(block.sourceStartUtf16),
                        rawDisplayText: rawDisplay,
                        sourceText: source
                    ) {
                        removedLocal.append(contentsOf: anchor.omittedLocal)
                        if let formatted = anchor.formattedDefaultTitle {
                            let target = NSRange(
                                location: displayStart + formatted.localStart,
                                length: formatted.replacement.utf16.count
                            )
                            if NSMaxRange(target) <= display.length {
                                display.replaceCharacters(in: target, with: formatted.replacement)
                            }
                        }
                        calloutTitles[index, default: []].append(anchor.rawRange)
                        calloutTitleKinds[index, default: []].append((rawRange: anchor.rawRange, kind: anchor.kind))
                    } else if run.length == 3 {
                        let start = Int(block.displayStart + run.start)
                        let end = start + 3
                        if start >= 0, end <= rawDisplay.length,
                           rawDisplay.character(at: start) == 0x0A,
                           rawDisplay.character(at: start + 1) == 0xFFFC,
                           rawDisplay.character(at: start + 2) == 0x0A {
                            let sourceRange = NSRange(
                                location: Int(block.sourceStartUtf16 + run.sourceStart),
                                length: Int(run.sourceLength)
                            )
                            if NSMaxRange(sourceRange) <= source.length {
                                let line = source.lineRange(for: sourceRange)
                                let before = NSRange(location: line.location, length: sourceRange.location - line.location)
                                let after = NSRange(location: NSMaxRange(sourceRange), length: NSMaxRange(line) - NSMaxRange(sourceRange))
                                if source.substring(with: before).trimmingCharacters(in: .whitespaces).isEmpty,
                                   source.substring(with: after).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                    let local = Int(run.start)
                                    removedLocal.append(local)
                                    if end < rawDisplay.length, [0x0A, 0x0D].contains(rawDisplay.character(at: end)) {
                                        removedLocal.append(local + 2)
                                    }
                                }
                            }
                        }
                    }
                }
                if !removedLocal.isEmpty {
                    removedLocal = Array(Set(removedLocal)).sorted()
                    for localOffset in removedLocal.reversed() {
                        let pos = displayStart + localOffset
                        if pos >= 0 && pos < display.length {
                            display.deleteCharacters(in: NSRange(location: pos, length: 1))
                        }
                    }
                    omittedOffsets[index] = removedLocal
                }
                var emptyPlaceholders = !info.isMmd
                    ? ReadingBlockHelpers.detectEmptyFencedCodeBlocks(
                        in: source,
                        blockSourceStart: Int(block.sourceStartUtf16),
                        blockSourceLength: Int(block.sourceLengthUtf16),
                        blockDisplayLength: originalLength,
                        runs: projections
                    )
                    : []
                var insertedTotal = 0
                if !emptyPlaceholders.isEmpty {
                    var basePositions: [Int] = []
                    basePositions.reserveCapacity(emptyPlaceholders.count)
                    for i in emptyPlaceholders.indices {
                        let raw = emptyPlaceholders[i].rawLocal
                        let removedBefore = removedLocal.filter { $0 < raw }.count
                        let basePos = raw - removedBefore
                        basePositions.append(basePos)
                        emptyPlaceholders[i].projectedLocal = basePos + insertedTotal
                        insertedTotal += emptyPlaceholders[i].length
                    }
                    for i in emptyPlaceholders.indices.reversed() {
                        let pos = min(max(0, displayStart + basePositions[i]), display.length)
                        display.insert("\u{200b}\n", at: pos)
                    }
                    insertedPlaceholders[index] = emptyPlaceholders
                }
                range.length = originalLength - removedLocal.count + insertedTotal
            }

            displayRanges.append(range)
            shift += range.length - originalLength
        }

        var runs: [SourceStyleRun] = []
        var codeBlocks: [CodeBlockDescriptor] = []

        for (index, block) in info.blocks.enumerated() {
            let range = displayRanges[index]
            let labelDelta = labelDeltas[index]
            let omitted = omittedOffsets[index] ?? []
            let placeholders = insertedPlaceholders[index] ?? []

            if fallbackBlocks.contains(index) {
                runs.append(SourceStyleRun(
                    start: UInt64(range.location),
                    length: UInt64(range.length),
                    mask: SourceStyleMask.codeBlock.rawValue
                ))
                continue
            }

            let projections = blockProjections[index]
            for run in projections {
                let rawStart = Int(run.start)
                var start = rawStart
                var length = Int(run.length)
                if labelDelta != 0 {
                    if start == 0 && SourceStyleMask(rawValue: run.mask).contains(.frontmatter) {
                        length += labelDelta
                    } else if start >= 1 {
                        start += labelDelta
                    }
                } else {
                    if !omitted.isEmpty {
                        let removedBefore = omitted.filter { $0 < start }.count
                        let removedInside = omitted.filter { $0 >= start && $0 < start + length }.count
                        start -= removedBefore
                        length = max(0, length - removedInside)
                    }
                    if !placeholders.isEmpty {
                        let addedBefore = placeholders.filter { $0.rawLocal <= rawStart }.reduce(0) { $0 + $1.length }
                        start += addedBefore
                    }
                }
                guard length > 0 else { continue }
                var mask = SourceStyleMask(rawValue: run.mask)
                if calloutTitles[index]?.contains(where: {
                    Int(run.start) < $0.upperBound && Int(run.start + run.length) > $0.lowerBound
                }) == true {
                    mask.formUnion([.calloutTitle, .callout])
                }
                if mask.contains(.wiki), !unresolvedStarts.isEmpty {
                    let sourceStart = Int(block.sourceStartUtf16 + run.sourceStart)
                    if Self.containsOffset(sourceStart, inSortedRanges: unresolvedStarts) {
                        mask.insert(.unresolved)
                    }
                }
                runs.append(SourceStyleRun(
                    start: UInt64(range.location + start),
                    length: UInt64(length),
                    mask: mask.rawValue
                ))
            }

            for placeholder in placeholders {
                runs.append(SourceStyleRun(
                    start: UInt64(range.location + placeholder.projectedLocal),
                    length: UInt64(placeholder.length),
                    mask: placeholder.mask.rawValue
                ))
            }

            if !info.isMmd && !block.diagram {
                let extracted = ReadingBlockHelpers.extractCodeBlocks(
                    blockSourceStart: Int(block.sourceStartUtf16),
                    blockSourceLength: Int(block.sourceLengthUtf16),
                    blockDisplayStart: range.location,
                    blockDisplayLength: range.length,
                    runs: projections,
                    sourceText: source,
                    omittedOffsets: omitted,
                    placeholders: placeholders,
                    labelDelta: labelDelta
                )
                codeBlocks.append(contentsOf: extracted.descriptors)
            }
        }

        codeBlocks.sort { $0.bodyRange.location < $1.bodyRange.location }

        return InlineReadingAssembly(
            displayText: display as String,
            displayLength: display.length,
            runs: runs,
            codeBlocks: codeBlocks,
            calloutTitleKinds: calloutTitleKinds,
            displayRanges: displayRanges,
            fallbackBlocks: fallbackBlocks,
            diagrams: diagrams,
            omittedOffsets: omittedOffsets,
            insertedPlaceholders: insertedPlaceholders,
            labelDeltas: labelDeltas
        )
    }

    /// O(log B) 二分定位 `EmbedContentInfo` 中的附件显示范围，并叠加属性条、Callout 裁除与空围栏位移。
    func displayRange(start: UInt64, length: UInt64, info: EmbedContentInfo) -> NSRange? {
        let blocks = info.blocks
        var low = 0
        var high = blocks.count
        while low < high {
            let mid = (low + high) / 2
            let blockEnd = blocks[mid].displayStart + blocks[mid].displayLength
            if blockEnd <= start {
                low = mid + 1
            } else {
                high = mid
            }
        }
        guard low < blocks.count else { return nil }
        let block = blocks[low]
        guard start >= block.displayStart,
              start < block.displayStart + block.displayLength,
              !fallbackBlocks.contains(low),
              low < displayRanges.count else { return nil }

        let rawLocal = Int(start - block.displayStart)
        let omitted = omittedOffsets[low] ?? []
        let placeholders = insertedPlaceholders[low] ?? []
        let labelDelta = low < labelDeltas.count ? labelDeltas[low] : 0
        let removedBefore = omitted.filter { $0 < rawLocal }.count
        let addedBefore = placeholders.filter { $0.rawLocal <= rawLocal }.reduce(0) { $0 + $1.length }
        let local = rawLocal - removedBefore + addedBefore + (rawLocal > 0 ? labelDelta : 0)
        let location = displayRanges[low].location + local
        guard location >= 0, location + Int(length) <= displayLength else { return nil }
        return NSRange(location: location, length: Int(length))
    }

    /// O(log B + log R) 二分把当前显示偏移映射回 `EmbedContentInfo.content` 的 UTF-16 源码偏移。
    func sourcePosition(at position: Int, info: EmbedContentInfo) -> Int? {
        guard position >= 0, !displayRanges.isEmpty else { return nil }
        var low = 0
        var high = displayRanges.count
        while low < high {
            let mid = (low + high) / 2
            if NSMaxRange(displayRanges[mid]) <= position {
                low = mid + 1
            } else {
                high = mid
            }
        }
        guard low < displayRanges.count, NSLocationInRange(position, displayRanges[low]) else { return nil }
        let block = info.blocks[low]
        let projectedLocal = position - displayRanges[low].location
        if fallbackBlocks.contains(low) {
            return Int(block.sourceStartUtf16) + projectedLocal
        }
        let rawLocal = originalDisplayOffset(projectedLocal, block: low)
        let blockRuns = block.runs
        var rLow = 0
        var rHigh = blockRuns.count
        while rLow < rHigh {
            let mid = (rLow + rHigh) / 2
            if Int(blockRuns[mid].start + blockRuns[mid].length) <= rawLocal {
                rLow = mid + 1
            } else {
                rHigh = mid
            }
        }
        guard rLow < blockRuns.count else { return Int(block.sourceStartUtf16) }
        let run = blockRuns[rLow]
        guard rawLocal >= Int(run.start), rawLocal < Int(run.start + run.length) else {
            return Int(block.sourceStartUtf16)
        }
        let base = Int(block.sourceStartUtf16 + run.sourceStartUtf16)
        if run.sourceLengthUtf16 == run.length {
            return base + (rawLocal - Int(run.start))
        }
        return base
    }

    private func originalDisplayOffset(_ projectedLocal: Int, block: Int) -> Int {
        let delta = block < labelDeltas.count ? labelDeltas[block] : 0
        var local = delta == 0 ? projectedLocal : max(0, projectedLocal - delta)
        if let placeholders = insertedPlaceholders[block] {
            var subtracted = 0
            for placeholder in placeholders where placeholder.projectedLocal + placeholder.length <= local {
                subtracted += placeholder.length
            }
            local = max(0, local - subtracted)
        }
        if let omitted = omittedOffsets[block] {
            for offset in omitted where offset <= local { local += 1 }
        }
        return local
    }

    private static func containsOffset(_ offset: Int, inSortedRanges ranges: [Range<Int>]) -> Bool {
        var low = 0
        var high = ranges.count
        while low < high {
            let mid = (low + high) / 2
            if ranges[mid].upperBound <= offset {
                low = mid + 1
            } else {
                high = mid
            }
        }
        return low < ranges.count && ranges[low].contains(offset)
    }
}

/// 共享只读内联块表面组件基类：统一托管 `DiagramTextView`、`SourceStyling`、`InlineReadingAssembly`、
/// 附件装配、Mermaid 子图折叠重排、文本布局片段委托与点击交互热区，供 `EmbeddedReadingView` 与 `AgentMarkdownContentView` 共享。
@MainActor
class InlineReadingSurfaceView: NSView, @preconcurrency NSTextLayoutManagerDelegate, NSGestureRecognizerDelegate {
    let textView = DiagramTextView(diagramLayout: true)
    let styling = SourceStyling()
    private(set) var assembly: InlineReadingAssembly?
    var diagrams: [NoteDiagram] = []
    var pendingCollapses: [UInt32: Set<String>] = [:]
    var diagramTasks: [UInt32: Task<Void, Never>] = [:]

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        textView.isReading = true
        textView.isEmbedded = true
        textView.isEditable = false
        textView.isSelectable = true
        textView.drawsBackground = false
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.lineFragmentPadding = 0
        textView.frame = CGRect(x: 0, y: 0, width: max(120, frameRect.width), height: 1)
        textView.autoresizingMask = [.width]
        textView.sourceStyling = styling
        textView.textLayoutManager?.delegate = self
        addSubview(textView)

        let click = NSClickGestureRecognizer(target: self, action: #selector(handleInlineSurfaceClick(_:)))
        click.delaysPrimaryMouseButtonEvents = false
        click.delegate = self
        textView.addGestureRecognizer(click)
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    /// 统一装配 `EmbedContentInfo` 到 `styling` 与 `textView`，含属性条、Callout 卡片与空/非空围栏代码卡。
    func installAssembledContent(
        info: EmbedContentInfo,
        preparedDiagrams: [NoteDiagram],
        fontSize: Double,
        bodyFont: String?,
        codeFont: String?,
        contrast: Bool,
        markUnresolvedWikiLinks: Bool = true
    ) -> InlineReadingAssembly {
        let built = InlineReadingAssembly.assemble(
            info: info,
            preparedDiagrams: preparedDiagrams,
            markUnresolvedWikiLinks: markUnresolvedWikiLinks
        )
        assembly = built
        diagrams = built.diagrams

        styling.installReading(
            built.runs,
            size: fontSize,
            bodyFont: bodyFont,
            codeFont: codeFont,
            contrast: contrast
        )
        styling.installReadingCodeBlocks(built.codeBlocks)
        let callouts = ReadingBlockHelpers.buildCalloutDescriptors(
            displayedText: built.displayText,
            displayRanges: built.displayRanges,
            calloutTitleKinds: built.calloutTitleKinds,
            omittedOffsets: built.omittedOffsets,
            insertedPlaceholders: built.insertedPlaceholders,
            labelDeltas: built.labelDeltas,
            styling: styling
        )
        styling.installReadingCallouts(callouts)

        textView.clearAttachedContent()
        textView.textStorage?.setAttributedString(
            NSAttributedString(string: built.displayText, attributes: styling.style(0))
        )
        textView.sourceUTF16Length = built.displayLength
        return built
    }

    func installCommonAttachments(
        info: EmbedContentInfo,
        media: [PreparedMedia],
        math: [PreparedMathBlock],
        fontSize: Double,
        vaultRoot: String,
        knowledge: KnowledgeMarkupInfo? = nil,
        knowledgeVersion: Int = 0,
        bodyFont: String?,
        codeFont: String?,
        onOpenTableLink: ((String, String?) -> Void)? = nil,
        onShowTag: ((String) -> Void)? = nil,
        refresh: (() -> Void)? = nil,
        installEmbed: ((NoteMedia, MediaView) -> Void)? = nil
    ) {
        guard let assembly else { return }
        let available = Double(textView.layoutContentWidth)
        let mediaItems = media.compactMap { item -> NoteMedia? in
            guard let range = assembly.displayRange(
                start: item.block.displayStart,
                length: item.block.displayLength,
                info: info
            ) else { return nil }
            return NoteMedia(range: range, prepared: item)
        }
        textView.installMedia(
            mediaItems,
            width: available,
            size: fontSize,
            vault: vaultRoot,
            knowledge: knowledge,
            knowledgeVersion: knowledgeVersion,
            bodyFont: bodyFont,
            codeFont: codeFont,
            onOpenLink: onOpenTableLink,
            onShowTag: onShowTag,
            refresh: refresh,
            prepare: installEmbed
        )

        let formulas = math.compactMap { item -> NoteMath? in
            guard let range = assembly.displayRange(
                start: item.block.displayStart,
                length: item.block.displayLength,
                info: info
            ) else { return nil }
            return NoteMath(range: range, prepared: item, offset: range.location)
        }
        textView.installInlineMath(
            formulas.filter { !$0.prepared.block.block },
            width: available,
            size: fontSize,
            replacing: NSRange(location: 0, length: textView.sourceUTF16Length)
        )
        textView.invalidateInlineMath()
        textView.installMath(formulas, width: available, size: fontSize)
        textView.installFormulaAccessibility(formulas)
    }

    func surfaceSourcePosition(at position: Int, info: EmbedContentInfo) -> Int? {
        assembly?.sourcePosition(at: position, info: info)
    }

    func surfaceHitsInteractiveElement(_ event: NSEvent) -> Bool {
        let point = textView.convert(event.locationInWindow, from: nil)
        if textView.codeCopyButtons.values.contains(where: { !$0.isHidden && $0.frame.contains(point) }) {
            return true
        }
        guard let position = textView.knowledgeCharacter(at: event) else { return false }
        let mask = SourceStyleMask(rawValue: styling.mask(at: position))
        return mask.containsAny([.wiki, .link, .tag])
    }

    func cancelSurfaceDiagramTasks() {
        diagramTasks.values.forEach { $0.cancel() }
        diagramTasks.removeAll(keepingCapacity: false)
    }

    func tearDownSurface() {
        cancelSurfaceDiagramTasks()
        assembly = nil
        diagrams = []
        pendingCollapses = [:]
        textView.onDocumentHeightChange = nil
        textView.tearDownForRemoval()
    }

    func handlePrimaryClick(_ event: NSEvent) {
        // 子类按宿主策略处理点击激活。
    }

    @objc private func handleInlineSurfaceClick(_ recognizer: NSClickGestureRecognizer) {
        guard let event = NSApp.currentEvent, event.clickCount == 1 else { return }
        let point = textView.convert(event.locationInWindow, from: nil)
        if textView.codeCopyButtons.values.contains(where: { !$0.isHidden && $0.frame.contains(point) }) {
            return
        }
        handlePrimaryClick(event)
    }

    func textLayoutManager(
        _ manager: NSTextLayoutManager,
        textLayoutFragmentFor location: any NSTextLocation,
        in element: NSTextElement
    ) -> NSTextLayoutFragment {
        let fragment = NoteLayoutFragment(textElement: element, range: nil)
        if let content = manager.textContentManager {
            textView.configure(
                fragment,
                at: content.offset(from: content.documentRange.location, to: location)
            )
        }
        return fragment
    }

    func gestureRecognizer(
        _ gestureRecognizer: NSGestureRecognizer,
        shouldRecognizeSimultaneouslyWith other: NSGestureRecognizer
    ) -> Bool {
        true
    }
}
