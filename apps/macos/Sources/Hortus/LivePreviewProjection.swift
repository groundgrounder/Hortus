import AppKit
import HortusApple

/// 编辑视图按行实时预览投影：保持底层 NSTextStorage 纯文本与 UTF-16 长度 100% 不变，
/// 仅在非活动行的显示 NSTextParagraph 中执行白名单标记隐藏与语义字符等长替换。
enum LivePreviewProjection {
    private static let wordJoiner: UTF16.CodeUnit = 0x2060
    private static let uncheckedBox: UTF16.CodeUnit = 0x2610
    private static let checkedBox: UTF16.CodeUnit = 0x2611

    /// 计算选区与输入法组合范围覆盖的物理行集合（升序、不重叠、合并相邻重复行）。
    /// 末尾恰好落在下一行行首的选区不误展开下一行。
    static func activeLineRanges(
        in text: NSString,
        selections: [NSRange],
        markedRange: NSRange = NSRange(location: NSNotFound, length: 0)
    ) -> [NSRange] {
        let length = text.length
        guard length > 0 else { return [] }
        var ranges: [NSRange] = []
        ranges.reserveCapacity(selections.count + 1)

        func addLineRanges(for raw: NSRange) {
            guard raw.location != NSNotFound else { return }
            let location = min(max(0, raw.location), length)
            let end = min(max(location, NSMaxRange(raw)), length)
            if end == location {
                let line = text.lineRange(for: NSRange(location: location, length: 0))
                ranges.append(line)
            } else {
                var queryLength = end - location
                let lastChar = text.character(at: end - 1)
                if lastChar == 0x0A || lastChar == 0x0D {
                    queryLength -= 1
                }
                let line = text.lineRange(for: NSRange(location: location, length: max(0, queryLength)))
                ranges.append(line)
            }
        }

        for selection in selections {
            addLineRanges(for: selection)
        }
        if markedRange.location != NSNotFound {
            addLineRanges(for: markedRange)
        }
        return normalize(ranges, limit: length)
    }

    /// 规范化为升序、互不相交的区间集合（相邻区间保持合并以便对称差最小化）。
    static func normalize(_ ranges: [NSRange], limit: Int) -> [NSRange] {
        guard !ranges.isEmpty else { return [] }
        let clamped: [NSRange] = ranges.compactMap { range in
            guard range.location != NSNotFound else { return nil }
            let start = min(max(0, range.location), limit)
            let end = min(max(start, NSMaxRange(range)), limit)
            return NSRange(location: start, length: end - start)
        }.sorted { lhs, rhs in
            if lhs.location != rhs.location { return lhs.location < rhs.location }
            return lhs.length < rhs.length
        }
        var merged: [NSRange] = []
        merged.reserveCapacity(clamped.count)
        for range in clamped {
            if let last = merged.last {
                if range.length == 0 && last.length == 0 && range.location == last.location {
                    continue
                }
                if last.length > 0 && range.length > 0 && range.location <= NSMaxRange(last) {
                    let newEnd = max(NSMaxRange(last), NSMaxRange(range))
                    merged[merged.count - 1] = NSRange(location: last.location, length: newEnd - last.location)
                    continue
                }
            }
            merged.append(range)
        }
        return merged
    }

    /// 计算新旧活动行集合的对称差 `(old \ new) ∪ (new \ old)`，仅返回非空且位于 `0...limit` 内的失效范围。
    static func symmetricDifference(old: [NSRange], new: [NSRange], limit: Int) -> [NSRange] {
        let a = normalize(old.filter { $0.length > 0 }, limit: limit)
        let b = normalize(new.filter { $0.length > 0 }, limit: limit)
        if a == b { return [] }
        var events: [(Int, Int)] = []
        events.reserveCapacity((a.count + b.count) * 2)
        for range in a {
            events.append((range.location, 1))
            events.append((NSMaxRange(range), -1))
        }
        for range in b {
            events.append((range.location, 2))
            events.append((NSMaxRange(range), -2))
        }
        events.sort { lhs, rhs in
            if lhs.0 != rhs.0 { return lhs.0 < rhs.0 }
            return lhs.1 < rhs.1
        }
        var result: [NSRange] = []
        var inA = false
        var inB = false
        var i = 0
        var prevPos = 0
        while i < events.count {
            let pos = events[i].0
            if pos > prevPos && (inA != inB) {
                let start = min(max(0, prevPos), limit)
                let end = min(max(start, pos), limit)
                if end > start {
                    if let last = result.last, NSMaxRange(last) == start {
                        result[result.count - 1] = NSRange(location: last.location, length: end - last.location)
                    } else {
                        result.append(NSRange(location: start, length: end - start))
                    }
                }
            }
            while i < events.count && events[i].0 == pos {
                switch events[i].1 {
                case 1: inA = true
                case -1: inA = false
                case 2: inB = true
                case -2: inB = false
                default: break
                }
                i += 1
            }
            prevPos = pos
        }
        return result
    }

    /// 文本编辑后平移既有活动行范围，确保随后切行/换行时的对称差与新坐标一致。
    static func shift(_ ranges: [NSRange], for original: NSRange, delta: Int, limit: Int) -> [NSRange] {
        guard !ranges.isEmpty else { return [] }
        let editStart = original.location
        let editEnd = NSMaxRange(original)
        let shifted: [NSRange] = ranges.map { range in
            var start = range.location
            var end = NSMaxRange(range)
            if start >= editEnd {
                start += delta
            } else if start > editStart {
                start = editStart
            }
            if end >= editEnd {
                end += delta
            } else if end > editStart {
                end = editStart
            }
            let clampedStart = min(max(0, start), limit)
            let clampedEnd = min(max(clampedStart, end), limit)
            return NSRange(location: clampedStart, length: clampedEnd - clampedStart)
        }
        return normalize(shifted, limit: limit)
    }

    private enum CharAction {
        case keep
        case hide
        case replace(UTF16.CodeUnit, mask: UInt32)
        case calloutTitle(UTF16.CodeUnit?)
    }

    /// 对单个非活动段落执行等长实时预览投影；输出 UTF-16 长度严格等于输入。
    @MainActor
    static func project(
        _ source: NSAttributedString,
        range: NSRange,
        styling: SourceStyling,
        fontSize: Double,
        documentText: NSString? = nil,
        skipInlineRanges: [NSRange] = [],
        footnotes: [Int: EditingTypography.Footnote] = [:],
        dark: Bool = false,
        increasedContrast: Bool = false
    ) -> NSAttributedString {
        let totalLength = source.length
        guard totalLength > 0 else { return source }
        let raw = source.string as NSString

        // 不隐藏、不替换行尾换行符。
        var contentLength = totalLength
        while contentLength > 0 {
            let unit = raw.character(at: contentLength - 1)
            if unit == 0x0A || unit == 0x0D {
                contentLength -= 1
            } else {
                break
            }
        }
        guard contentLength > 0 else { return source }

        // 收集当前段落的 UTF-16 字符与逐字符语义掩码。
        var chars = [UTF16.CodeUnit](repeating: 0, count: contentLength)
        raw.getCharacters(&chars, range: NSRange(location: 0, length: contentLength))

        var masks = [UInt32](repeating: 0, count: contentLength)
        let contentDocRange = NSRange(location: range.location, length: contentLength)
        styling.overlapping(contentDocRange) { run, intersection in
            let localStart = intersection.location - range.location
            let localEnd = localStart + intersection.length
            for index in localStart..<localEnd {
                masks[index] = run.mask
            }
        }

        // Frontmatter 正文整行保持原样可见。
        if masks.contains(where: { SourceStyleMask(rawValue: $0).contains(.frontmatter) }) {
            return source
        }

        var actions = [CharAction](repeating: .keep, count: contentLength)
        var changed = false

        let localSkipped: [Range<Int>] = skipInlineRanges.compactMap { skipped in
            let inter = NSIntersectionRange(skipped, contentDocRange)
            guard inter.length > 0 else { return nil }
            let lower = inter.location - range.location
            return lower..<(lower + inter.length)
        }

        func isSkipped(_ index: Int) -> Bool {
            guard !localSkipped.isEmpty else { return false }
            return localSkipped.contains { index >= $0.lowerBound && index < $0.upperBound }
        }

        func markHide(_ subrange: Range<Int>) {
            guard !subrange.isEmpty else { return }
            for index in subrange where !isSkipped(index) {
                actions[index] = .hide
                changed = true
            }
        }

        // 排除代码围栏/代码块/注释/Frontmatter 以及行内公式源码，不误隐藏其中的符号。
        func isInlineMarker(_ index: Int) -> Bool {
            guard !isSkipped(index) else { return false }
            let mask = SourceStyleMask(rawValue: masks[index])
            return mask.contains(.marker) && !mask.containsAny([.codeBlock, .fencedCode, .comment, .frontmatter])
        }

        // 0. 水平分隔线（SourceStyleMask.rule）：隐藏源码字符，保留正文行高，由 NoteLayoutFragment 绘制细线。
        var resolvedCalloutKind: CalloutKind = .note
        var hasRule = false
        for index in 0..<contentLength where SourceStyleMask(rawValue: masks[index]).contains(.rule) {
            actions[index] = .hide
            hasRule = true
            changed = true
        }

        // 1. 块级行首前缀解析（支持嵌套引用）。
        var cursor = 0
        while cursor < contentLength {
            var p = cursor
            var spaces = 0
            while p < contentLength && spaces < 3 && chars[p] == 0x20 && isInlineMarker(p) {
                p += 1
                spaces += 1
            }
            if p < contentLength && chars[p] == 0x3E && isInlineMarker(p) { // '>'
                var end = p + 1
                if end < contentLength && chars[end] == 0x20 && isInlineMarker(end) {
                    end += 1
                }
                markHide(cursor..<end)
                cursor = end
            } else {
                break
            }
        }

        // 若整行是水平分隔线（含引用内分隔线），块前缀已处理完毕，直接进入投影输出。
        if !hasRule {
            // 2. Callout 标题行：`> [!type] Title` 或 `> [!type]`
            var calloutHandled = false
            let calloutMarker: SourceStyleMask = [.callout, .marker]
            if cursor < contentLength && SourceStyleMask(rawValue: masks[cursor]).contains(calloutMarker)
                && chars[cursor] == 0x5B && cursor + 1 < contentLength && chars[cursor + 1] == 0x21 {
                var end = cursor + 2
                while end < contentLength && SourceStyleMask(rawValue: masks[end]).contains(calloutMarker) {
                    let ch = chars[end]
                    end += 1
                    if ch == 0x5D { break } // ']'
                }
                if end > cursor + 2 && chars[end - 1] == 0x5D {
                    calloutHandled = true
                    let rawType = String(utf16CodeUnits: Array(chars[(cursor + 2)..<(end - 1)]), count: (end - 1) - (cursor + 2))
                    resolvedCalloutKind = CalloutKind.from(rawType: rawType)
                    var titleStart = end
                    while titleStart < contentLength && (chars[titleStart] == 0x20 || chars[titleStart] == 0x09) {
                        titleStart += 1
                    }
                    // 检查 Title 是否非空（排除纯空白）。
                    var titleEnd = contentLength
                    while titleEnd > titleStart && (chars[titleEnd - 1] == 0x20 || chars[titleEnd - 1] == 0x09) {
                        titleEnd -= 1
                    }
                    if titleStart < titleEnd {
                        // 有自定义标题：隐藏 `[!type]` 及紧随空白，加粗高亮呈现清洁标题。
                        markHide(cursor..<titleStart)
                        for index in titleStart..<contentLength where !SourceStyleMask(rawValue: masks[index]).containsAny([.comment, .codeBlock, .fencedCode]) {
                            actions[index] = .calloutTitle(nil)
                        }
                        changed = true
                        cursor = titleStart
                    } else {
                        // 无自定义标题：在原 `[!type]` 等长范围内展示首字母大写的清洁类型名。
                        let displayTitle = MacTextUtilities.formatCalloutTitle(rawType)
                        let units = Array(displayTitle.utf16)
                        let slotLength = end - cursor
                        if !units.isEmpty && units.count <= slotLength {
                            for offset in 0..<units.count {
                                actions[cursor + offset] = .calloutTitle(units[offset])
                            }
                            if units.count < slotLength {
                                markHide((cursor + units.count)..<end)
                            }
                            changed = true
                        } else {
                            // 极端多码点回退：去括号保留类型词，保证等长且无截断。
                            markHide(cursor..<(cursor + 2))
                            markHide((end - 1)..<end)
                            for index in (cursor + 2)..<(end - 1) {
                                actions[index] = .calloutTitle(nil)
                            }
                            changed = true
                        }
                        cursor = end
                    }
                }
            }

            // 3. ATX 标题前缀 `# `..`###### ` 与闭合尾部 ` ##`
            if !calloutHandled && cursor < contentLength && SourceStyleMask(rawValue: masks[cursor]).hasHeading {
                var p = cursor
                while p < contentLength && (chars[p] == 0x20 || chars[p] == 0x09)
                    && isInlineMarker(p) && SourceStyleMask(rawValue: masks[p]).hasHeading {
                    p += 1
                }
                if p < contentLength && chars[p] == 0x23 && isInlineMarker(p) && SourceStyleMask(rawValue: masks[p]).hasHeading {
                    var q = p
                    while q < contentLength && chars[q] == 0x23 && isInlineMarker(q) && SourceStyleMask(rawValue: masks[q]).hasHeading {
                        q += 1
                    }
                    let afterHashes = q
                    while q < contentLength && (chars[q] == 0x20 || chars[q] == 0x09)
                        && isInlineMarker(q) && SourceStyleMask(rawValue: masks[q]).hasHeading {
                        q += 1
                    }
                    // 避免误匹配紧跟标签正文的 `#tag`：标题 `#` 后必为空白或行尾。
                    if q > afterHashes || q == contentLength {
                        markHide(cursor..<q)
                        cursor = q
                    }
                }
                // 闭合尾部 ` ##`
                var tail = contentLength
                while tail > cursor && (chars[tail - 1] == 0x20 || chars[tail - 1] == 0x09)
                    && isInlineMarker(tail - 1) && SourceStyleMask(rawValue: masks[tail - 1]).hasHeading {
                    tail -= 1
                }
                let hashEnd = tail
                while tail > cursor && chars[tail - 1] == 0x23
                    && isInlineMarker(tail - 1) && SourceStyleMask(rawValue: masks[tail - 1]).hasHeading {
                    tail -= 1
                }
                if tail < hashEnd && tail > cursor
                    && (chars[tail - 1] == 0x20 || chars[tail - 1] == 0x09)
                    && isInlineMarker(tail - 1) && SourceStyleMask(rawValue: masks[tail - 1]).hasHeading {
                    while tail > cursor && (chars[tail - 1] == 0x20 || chars[tail - 1] == 0x09)
                        && isInlineMarker(tail - 1) && SourceStyleMask(rawValue: masks[tail - 1]).hasHeading {
                        tail -= 1
                    }
                    markHide(tail..<contentLength)
                }
            }

            // 4. 列表前缀：无序列表 `-`/`*`/`+` -> `•`/`◦`/`▪`，任务复选框 -> `☐`/`☑`，有序列表保留原样。
            if !calloutHandled && cursor < contentLength && !SourceStyleMask(rawValue: masks[cursor]).hasHeading {
                var m = cursor
                while m < contentLength && (chars[m] == 0x20 || chars[m] == 0x09) {
                    m += 1
                }
                if m < contentLength && isInlineMarker(m) && !SourceStyleMask(rawValue: masks[m]).containsAny([.inlineCode, .image, .rule]) {
                    let ch = chars[m]
                    if ch == 0x2D || ch == 0x2A || ch == 0x2B { // '-', '*', '+'
                        var s = m + 1
                        while s < contentLength && (chars[s] == 0x20 || chars[s] == 0x09) && isInlineMarker(s) {
                            s += 1
                        }
                        if s > m + 1 {
                            let baseMask = masks[m] & ~SourceStyleMask.marker.rawValue
                            // 检查紧随其后的任务复选框 `[ ]` / `[x]` / `[X]`
                            if s + 2 < contentLength
                                && chars[s] == 0x5B // '['
                                && (chars[s + 1] == 0x20 || chars[s + 1] == 0x78 || chars[s + 1] == 0x58)
                                && chars[s + 2] == 0x5D // ']'
                                && isInlineMarker(s) && isInlineMarker(s + 1) && isInlineMarker(s + 2)
                                && (s + 3 == contentLength || chars[s + 3] == 0x20 || chars[s + 3] == 0x09) {
                                let checked = chars[s + 1] != 0x20
                                actions[m] = .replace(checked ? checkedBox : uncheckedBox, mask: baseMask)
                                markHide((m + 1)..<(s + 3))
                                changed = true
                                cursor = s + 3
                            } else {
                                let depth: Int
                                if let documentText {
                                    depth = MacTypography.listNestingDepth(
                                        in: documentText,
                                        range: range,
                                        isReading: false,
                                        styling: styling
                                    )
                                } else {
                                    depth = MacTypography.listNestingDepth(
                                        in: raw,
                                        range: NSRange(location: 0, length: totalLength),
                                        isReading: false,
                                        styling: nil
                                    )
                                }
                                actions[m] = .replace(MacTypography.unorderedBullet(forDepth: depth), mask: baseMask)
                                changed = true
                                cursor = s
                            }
                        }
                    } else if ch >= 0x30 && ch <= 0x39 {
                        // 有序列表编号保留原字符，使用与阅读态一致的正文样式。
                        var s = m
                        while s < contentLength && chars[s] >= 0x30 && chars[s] <= 0x39 && isInlineMarker(s) {
                            s += 1
                        }
                        if s < contentLength && (chars[s] == 0x2E || chars[s] == 0x29) && isInlineMarker(s) {
                            for index in m...s {
                                actions[index] = .replace(chars[index], mask: masks[index] & ~SourceStyleMask.marker.rawValue)
                            }
                            changed = true
                            s += 1
                            while s < contentLength && (chars[s] == 0x20 || chars[s] == 0x09) && isInlineMarker(s) {
                                s += 1
                            }
                            cursor = s
                        }
                    }
                }
            }

            // 5. 行内白名单投影（基于语义主段锚定，精确切分相邻合并的 Marker 片段）。
            if cursor < contentLength {
                projectInline(
                    chars: chars,
                    masks: masks,
                    start: cursor,
                    end: contentLength,
                    isInlineMarker: isInlineMarker,
                    markHide: markHide
                )
            }
        }

        // The Rust reading model supplies numbering and offsets for both references and definitions.
        var index = 0
        while index < contentLength {
            if SourceStyleMask(rawValue: masks[index]).contains(.comment) {
                let start = index
                while index < contentLength && SourceStyleMask(rawValue: masks[index]).contains(.comment) { index += 1 }
                let comment = EditingTypography.commentRange(around: NSRange(location: start, length: index - start), in: raw)
                let end = min(contentLength, NSMaxRange(comment))
                let extraSpace = end < contentLength && comment.location > 0
                    && chars[comment.location - 1] == 0x20 && chars[end] == 0x20
                markHide(comment.location..<(end + (extraSpace ? 1 : 0)))
                index = end
            } else if let footnote = footnotes[range.location + index], footnote.length <= contentLength - index {
                let units = Array(footnote.display.utf16)
                if units.count <= footnote.length {
                    for (offset, unit) in units.enumerated() {
                        actions[index + offset] = .replace(
                            unit,
                            mask: SourceStyleMask.footnote.rawValue | (masks[index] & SourceStyleMask.quote.rawValue)
                        )
                    }
                    markHide((index + units.count)..<(index + footnote.length))
                    changed = true
                }
                index += footnote.length
            } else {
                index += 1
            }
        }
        guard changed else { return source }
        return buildProjectedString(
            from: source,
            chars: chars,
            actions: actions,
            styling: styling,
            fontSize: fontSize,
            calloutKind: resolvedCalloutKind,
            dark: dark,
            increasedContrast: increasedContrast
        )
    }

    private static func projectInline(
        chars: [UTF16.CodeUnit],
        masks: [UInt32],
        start: Int,
        end: Int,
        isInlineMarker: (Int) -> Bool,
        markHide: (Range<Int>) -> Void
    ) {
        func forEachSpan(where predicate: (Int) -> Bool, body: (Int, Int) -> Void) {
            var index = start
            while index < end {
                if predicate(index) {
                    let spanStart = index
                    index += 1
                    while index < end && predicate(index) {
                        index += 1
                    }
                    body(spanStart, index)
                } else {
                    index += 1
                }
            }
        }

        // 5.1 双链 [[target]] 与 [[target|alias]]（排除嵌入 ![[...]]，即 !contains(.image)）。
        forEachSpan(where: { i in
            let mask = SourceStyleMask(rawValue: masks[i])
            return mask.contains(.wikiLink) && !mask.containsAny([.image, .marker])
        }) { s, e in
            if s >= start + 2 && chars[s - 2] == 0x5B && chars[s - 1] == 0x5B
                && isInlineMarker(s - 2) && isInlineMarker(s - 1) {
                markHide((s - 2)..<s)
            }
            if e + 1 < end && chars[e] == 0x5D && chars[e + 1] == 0x5D
                && isInlineMarker(e) && isInlineMarker(e + 1) {
                markHide(e..<(e + 2))
            }
            // 查找第一个未转义的 `|` 作为别名分隔符（忽略 `\|`）。
            var pipeIndex: Int?
            for index in s..<e where chars[index] == 0x7C {
                var backslashes = 0
                var back = index - 1
                while back >= s && chars[back] == 0x5C {
                    backslashes += 1
                    back -= 1
                }
                if backslashes % 2 == 0 {
                    pipeIndex = index
                    break
                }
            }
            if let pipe = pipeIndex {
                let hasAlias = ((pipe + 1)..<e).contains { chars[$0] != 0x20 && chars[$0] != 0x09 }
                if hasAlias {
                    markHide(s..<(pipe + 1))
                } else {
                    markHide(pipe..<e)
                }
            }
        }

        // 5.2 普通链接 [text](url)（排除双链 .wiki 与图片 .image）。
        forEachSpan(where: { i in
            let mask = SourceStyleMask(rawValue: masks[i])
            return mask.contains(.link) && !mask.containsAny([.wiki, .image])
        }) { s, e in
            if s >= start + 1 && chars[s - 1] == 0x5B && isInlineMarker(s - 1) {
                markHide((s - 1)..<s)
            }
            if e < end && chars[e] == 0x5D && isInlineMarker(e) {
                var closeEnd = e + 1
                if closeEnd < end && chars[closeEnd] == 0x28 && isInlineMarker(closeEnd) { // '('
                    closeEnd = consumeBalancedParentheses(chars: chars, from: closeEnd, end: end, isInlineMarker: isInlineMarker)
                } else {
                    var probe = closeEnd
                    while probe < end && (chars[probe] == 0x20 || chars[probe] == 0x09) && isInlineMarker(probe) {
                        probe += 1
                    }
                    if probe < end && chars[probe] == 0x5B && isInlineMarker(probe) { // '[' ref link
                        var q = probe + 1
                        while q < end && isInlineMarker(q) {
                            let ch = chars[q]
                            q += 1
                            if ch == 0x5D { break }
                        }
                        closeEnd = q
                    }
                }
                markHide(e..<closeEnd)
            }
        }

        // 5.3 行内代码 `code` / ``code``
        forEachSpan(where: {
            let mask = SourceStyleMask(rawValue: masks[$0])
            return mask.contains(.inlineCode) && !mask.containsAny([.codeBlock, .fencedCode, .image])
        }) { s, e in
            var left = s
            while left > start && chars[left - 1] == 0x60 && isInlineMarker(left - 1) {
                left -= 1
            }
            if left < s { markHide(left..<s) }
            var right = e
            while right < end && chars[right] == 0x60 && isInlineMarker(right) {
                right += 1
            }
            if right > e { markHide(e..<right) }
        }

        // 5.4 高亮 ==text==
        forEachSpan(where: {
            let mask = SourceStyleMask(rawValue: masks[$0])
            return mask.contains(.highlight) && !mask.contains(.image)
        }) { s, e in
            if s >= start + 2 && chars[s - 2] == 0x3D && chars[s - 1] == 0x3D
                && isInlineMarker(s - 2) && isInlineMarker(s - 1) {
                markHide((s - 2)..<s)
            }
            if e + 1 < end && chars[e] == 0x3D && chars[e + 1] == 0x3D
                && isInlineMarker(e) && isInlineMarker(e + 1) {
                markHide(e..<(e + 2))
            }
        }

        // 5.5 删除线 ~~text~~
        forEachSpan(where: {
            let mask = SourceStyleMask(rawValue: masks[$0])
            return mask.contains(.strike) && !mask.contains(.image)
        }) { s, e in
            if s >= start + 2 && chars[s - 2] == 0x7E && chars[s - 1] == 0x7E
                && isInlineMarker(s - 2) && isInlineMarker(s - 1) {
                markHide((s - 2)..<s)
            }
            if e + 1 < end && chars[e] == 0x7E && chars[e + 1] == 0x7E
                && isInlineMarker(e) && isInlineMarker(e + 1) {
                markHide(e..<(e + 2))
            }
        }

        // 5.6 加粗 **text** / __text__
        forEachSpan(where: {
            let mask = SourceStyleMask(rawValue: masks[$0])
            return mask.contains(.strong) && !mask.contains(.image)
        }) { s, e in
            if s >= start + 2 && chars[s - 2] == chars[s - 1]
                && (chars[s - 2] == 0x2A || chars[s - 2] == 0x5F)
                && isInlineMarker(s - 2) && isInlineMarker(s - 1) {
                markHide((s - 2)..<s)
            }
            if e + 1 < end && chars[e] == chars[e + 1]
                && (chars[e] == 0x2A || chars[e] == 0x5F)
                && isInlineMarker(e) && isInlineMarker(e + 1) {
                markHide(e..<(e + 2))
            }
        }

        // 5.7 斜体 *text* / _text_（含同层嵌套如 *_nested_*）
        forEachSpan(where: {
            let mask = SourceStyleMask(rawValue: masks[$0])
            return mask.contains(.emphasis) && !mask.contains(.image)
        }) { s, e in
            if s >= start + 1 && (chars[s - 1] == 0x2A || chars[s - 1] == 0x5F) && isInlineMarker(s - 1) {
                markHide((s - 1)..<s)
            }
            if e < end && (chars[e] == 0x2A || chars[e] == 0x5F) && isInlineMarker(e) {
                markHide(e..<(e + 1))
            }
        }

        // 嵌套同级强调（例如 *_text_* 内层 `_` 带有 Emphasis | Marker）
        for index in start..<end where isInlineMarker(index)
            && SourceStyleMask(rawValue: masks[index]).containsAny([.strong, .emphasis])
            && !SourceStyleMask(rawValue: masks[index]).contains(.image) {
            if chars[index] == 0x2A || chars[index] == 0x5F {
                markHide(index..<(index + 1))
            }
        }
    }

    private static func consumeBalancedParentheses(
        chars: [UTF16.CodeUnit],
        from openParen: Int,
        end: Int,
        isInlineMarker: (Int) -> Bool
    ) -> Int {
        var index = openParen + 1
        var depth = 1
        var inAngle = false
        var escaped = false
        while index < end && isInlineMarker(index) && depth > 0 {
            let ch = chars[index]
            if escaped {
                escaped = false
            } else if ch == 0x5C { // '\'
                escaped = true
            } else if ch == 0x3C && !inAngle { // '<'
                inAngle = true
            } else if ch == 0x3E && inAngle { // '>'
                inAngle = false
            } else if !inAngle {
                if ch == 0x28 { depth += 1 }
                else if ch == 0x29 { depth -= 1 }
            }
            index += 1
        }
        return index
    }

    @MainActor
    private static func buildProjectedString(
        from source: NSAttributedString,
        chars: [UTF16.CodeUnit],
        actions: [CharAction],
        styling: SourceStyling,
        fontSize: Double,
        calloutKind: CalloutKind,
        dark: Bool,
        increasedContrast: Bool
    ) -> NSAttributedString {
        let projected = NSMutableAttributedString(attributedString: source)
        let calloutAttributes = MacTypography.calloutTitleAttributes(
            fontSize: fontSize,
            bodyFont: styling.bodyFontFamily,
            kind: calloutKind,
            dark: dark,
            increasedContrast: increasedContrast
        )
        var index = 0
        while index < actions.count {
            switch actions[index] {
            case .keep:
                index += 1
            case .hide:
                let runStart = index
                index += 1
                while index < actions.count, case .hide = actions[index] {
                    index += 1
                }
                let runRange = NSRange(location: runStart, length: index - runStart)
                let replacement = String(repeating: "\u{2060}", count: runRange.length)
                projected.replaceCharacters(in: runRange, with: replacement)
                // 保留字体与段落样式确保行高不坍缩，仅清除前景色、背景色、微胶囊与删除线。
                projected.addAttribute(.foregroundColor, value: NSColor.clear, range: runRange)
                projected.removeAttribute(.backgroundColor, range: runRange)
                projected.removeAttribute(.inlinePill, range: runRange)
                projected.removeAttribute(.strikethroughStyle, range: runRange)
                projected.removeAttribute(.underlineStyle, range: runRange)
            case .replace(let unit, let mask):
                let runRange = NSRange(location: index, length: 1)
                let replacement = String(utf16CodeUnits: [unit], count: 1)
                projected.replaceCharacters(in: runRange, with: replacement)
                projected.setAttributes(styling.style(mask), range: runRange)
                index += 1
            case .calloutTitle(let unit):
                let runRange = NSRange(location: index, length: 1)
                if let unit {
                    let replacement = String(utf16CodeUnits: [unit], count: 1)
                    projected.replaceCharacters(in: runRange, with: replacement)
                }
                projected.addAttributes(calloutAttributes, range: runRange)
                index += 1
            }
        }
        assert(projected.length == source.length, "实时预览投影必须保持严格等长 UTF-16")
        return projected
    }
}
