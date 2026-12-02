import AppKit
import CoreText
import HortusCore
import HortusApple

/// macOS 端排版节奏与列表悬挂缩进（仅收口于 macOS 层，不改 apps/apple）。
enum MacTypography {
    private static let wordJoiner: UTF16.CodeUnit = 0x2060
    private static let bullet: UTF16.CodeUnit = 0x2022
    private static let uncheckedBox: UTF16.CodeUnit = 0x2610
    private static let checkedBox: UTF16.CodeUnit = 0x2611

    /// 标题字号倍率：H1 1.80×（27 pt）、H2 1.35×（~20 pt）、H3 1.18×（~18 pt）、H4–H6 1.0×。
    static func headingScale(level: Int) -> Double {
        switch level {
        case 1: return 1.80
        case 2: return 1.35
        case 3: return 1.18
        default: return 1.0
        }
    }

    /// 标题原生系统字体（保持系统无衬线字体与浅/深配色，不改 apps/apple）。
    static func headingFont(for mask: UInt32, fontSize: Double) -> NSFont? {
        let heading = Int(mask >> 24)
        guard heading > 0 else { return nil }
        let size = fontSize * headingScale(level: heading)
        let code = (mask & 48) != 0
        let weight: NSFont.Weight
        if code {
            weight = .regular
        } else if heading <= 2 || (mask & 2) != 0 {
            weight = .bold
        } else {
            weight = .semibold
        }
        var font = code
            ? NSFont.monospacedSystemFont(ofSize: size, weight: weight)
            : NSFont.systemFont(ofSize: size, weight: weight)
        if mask & 4 != 0 {
            font = NSFontManager.shared.convert(font, toHaveTrait: .italicFontMask)
        }
        return font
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

    /// 阅读态普通段落段后留白（15 pt 时 13 pt），拉开块间阅读节奏。
    static func readingBodyParagraphSpacing(fontSize: Double) -> CGFloat {
        max(6, (fontSize * 0.85).rounded())
    }

    /// 阅读态列表项紧凑呼吸间距（15 pt 时 5 pt）。
    static func readingListParagraphSpacing(fontSize: Double) -> CGFloat {
        max(3, (5.0 * fontSize / 15.0).rounded())
    }

    /// 编辑态正文段后轻量间距（2 pt），保留 Markdown 原生空行不叠加过宽。
    static func editingBodyParagraphSpacing(fontSize: Double) -> CGFloat {
        2
    }

    /// 列表统一块级左缩进（15 pt 时 17 pt），相对正文形成清晰块级层次。
    static func baseListIndent(fontSize: Double) -> CGFloat {
        (fontSize * 1.15).rounded()
    }

    /// 引用块与 Callout 段落文字左缩进（15 pt 时 16 pt）。
    static func quoteIndent(fontSize: Double) -> CGFloat {
        max(12, (16.0 * fontSize / 15.0).rounded())
    }

    static func paragraphStyle(for mask: UInt32, fontSize: Double, isReading: Bool) -> NSMutableParagraphStyle {
        let heading = Int(mask >> 24)
        let isCodeBlock = (mask & (32 | 65536)) != 0
        let isFrontmatter = (mask & 16384) != 0
        let isRule = (mask & 32768) != 0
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
            paragraph.paragraphSpacing = isReading
                ? readingBodyParagraphSpacing(fontSize: fontSize)
                : editingBodyParagraphSpacing(fontSize: fontSize)
        }
        return paragraph
    }

    /// 为最终显示段落补齐列表悬挂缩进（阅读态与编辑态活动/非活动行统一生效）以及空行段距收口。
    @MainActor
    static func applyParagraphLayout(
        to source: NSAttributedString,
        range: NSRange,
        styling: SourceStyling,
        isReading: Bool,
        isMmd: Bool,
        fontSize: Double,
        availableWidth: CGFloat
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

        // 纯空行不额外叠加 paragraphSpacing，避免编辑/阅读态空行被拉得过宽。
        if contentLength == 0 {
            if let existing = source.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle,
               existing.paragraphSpacing > 0 || existing.paragraphSpacingBefore > 0 || existing.headIndent > 0 || existing.firstLineHeadIndent > 0 {
                let updated = NSMutableAttributedString(attributedString: source)
                let mutable = (existing.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
                mutable.paragraphSpacing = 0
                mutable.paragraphSpacingBefore = 0
                mutable.firstLineHeadIndent = 0
                mutable.headIndent = 0
                updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
                return updated
            }
            return source
        }

        var paragraphMask: UInt32 = 0
        let contentDocRange = NSRange(location: range.location, length: contentLength)
        styling.overlapping(contentDocRange) { run, _ in
            paragraphMask |= run.mask
        }
        let isFirstParagraph = range.location == 0
        let headingLevel = Int(paragraphMask >> 24)
        let isQuote = (paragraphMask & (64 | 4096)) != 0
        let quoteLeftIndent = isQuote ? quoteIndent(fontSize: fontSize) : 0

        // 标题段落：文首（offset == 0）段前距归零；引用内标题同步应用引用左缩进。
        if headingLevel > 0 {
            let baseStyle = (source.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle)
                ?? paragraphStyle(for: paragraphMask, fontSize: fontSize, isReading: isReading)
            let needsZeroBefore = isFirstParagraph && baseStyle.paragraphSpacingBefore > 0
            if !needsZeroBefore && !isQuote { return source }
            let updated = NSMutableAttributedString(attributedString: source)
            let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
            if needsZeroBefore { mutable.paragraphSpacingBefore = 0 }
            if isQuote {
                mutable.firstLineHeadIndent = quoteLeftIndent
                mutable.headIndent = quoteLeftIndent
            }
            updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
            return updated
        }

        // 代码块、Frontmatter、水平分隔线不套用列表悬挂缩进或引用文字缩进。
        guard (paragraphMask & (32 | 65536 | 16384 | 32768)) == 0 else {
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
            ?? paragraphStyle(for: 0, fontSize: fontSize, isReading: isReading)

        if let prefixEnd = listPrefixEnd(chars: chars, masks: masks, isReading: isReading) {
            let blockIndent = quoteLeftIndent + baseListIndent(fontSize: fontSize)
            let measuredEnd = measureVisiblePrefixWidth(
                source,
                prefixLength: prefixEnd,
                paragraphStyle: baseStyle,
                startingX: blockIndent
            )
            let maxIndent = max(blockIndent, availableWidth * 0.45)
            let headIndent = min(measuredEnd, maxIndent)

            let updated = NSMutableAttributedString(attributedString: source)
            let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
            mutable.firstLineHeadIndent = blockIndent
            mutable.headIndent = headIndent
            if isFirstParagraph { mutable.paragraphSpacingBefore = 0 }
            if isReading {
                mutable.paragraphSpacing = readingListParagraphSpacing(fontSize: fontSize)
            }
            updated.addAttribute(.paragraphStyle, value: mutable, range: NSRange(location: 0, length: updated.length))
            return updated
        }

        if isQuote {
            let updated = NSMutableAttributedString(attributedString: source)
            let mutable = (baseStyle.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
            mutable.firstLineHeadIndent = quoteLeftIndent
            mutable.headIndent = quoteLeftIndent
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

    /// 识别当前显示段落是否为列表项，返回正文起点的本地 UTF-16 偏移（含前导缩进、列表符/复选框/编号及紧随空白）。
    static func listPrefixEnd(chars: [UTF16.CodeUnit], masks: [UInt32], isReading: Bool) -> Int? {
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

        // 前导缩进（空格、Tab 与已被隐藏的零宽字符）。
        while cursor < count && (chars[cursor] == 0x20 || chars[cursor] == 0x09 || chars[cursor] == wordJoiner) {
            cursor += 1
        }
        guard cursor < count else { return nil }
        let m = cursor
        let ch = chars[m]

        // 1. 阅读态或编辑态非活动行的无序列表圆点 `•`
        if ch == bullet {
            guard isReading || isSourceMarker(m) else { return nil }
            var s = m + 1
            while s < count && chars[s] == wordJoiner { s += 1 }
            let spaceStart = s
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09 || chars[s] == wordJoiner) { s += 1 }
            return (s > spaceStart || s == count) ? s : nil
        }

        // 2. 阅读态或编辑态非活动行的任务复选框 `☐` / `☑`
        if ch == uncheckedBox || ch == checkedBox {
            guard isReading || isSourceMarker(m) else { return nil }
            var s = m + 1
            while s < count && chars[s] == wordJoiner { s += 1 }
            let spaceStart = s
            while s < count && (chars[s] == 0x20 || chars[s] == 0x09 || chars[s] == wordJoiner) { s += 1 }
            return (s > spaceStart || s == count) ? s : nil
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
                return t
            }
            return s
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
            return s > spaceStart ? s : nil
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
        let raw = attributed.string as NSString
        var chars = [UTF16.CodeUnit](repeating: 0, count: prefixLength)
        raw.getCharacters(&chars, range: NSRange(location: 0, length: prefixLength))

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
        while index < prefixLength {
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
            while index < prefixLength && chars[index] != wordJoiner && chars[index] != 0x09 {
                index += 1
            }
            segment.append(attributed.attributedSubstring(from: NSRange(location: start, length: index - start)))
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
    private var attributes: [UInt32: [NSAttributedString.Key: Any]] = [:]
    private var fontSize = 0.0
    private var contrast = false
    private(set) var isReading = false

    func reset() {
        generation += 1; task?.cancel(); task = nil
        runs = []; revision = .max; force = true; again = false; pending = false
        openedAt = ProcessInfo.processInfo.systemUptime
        openMilliseconds = 0
        openDisplayedAt = 0
        openPhases = [:]
    }
    func schedule(view: DiagramTextView, document: NoteDocument?, size: Double, force: Bool = false) {
        guard let document, !view.compositionActive else { return }
        let contrast = view.increasedContrast
        if fontSize != size || self.contrast != contrast || isReading != view.isReading {
            fontSize = size; self.contrast = contrast; isReading = view.isReading; attributes = [:]; self.force = true
        }
        self.force = self.force || force
        guard self.force || revision != document.revision else { return }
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
                    if styles.revision == document.revision {
                        lastCoreMilliseconds = styles.coreMilliseconds; lastFFIMilliseconds = styles.ffiMilliseconds
                        let applyStart = ProcessInfo.processInfo.systemUptime
                        view.editingCoordinator?.willApplyStyles()
                        apply(styles.runs, to: view)
                        revision = styles.revision
                        view.layoutSubtreeIfNeeded()
                        view.editingCoordinator?.didApplyStyles()
                        view.displayIfNeeded()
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
                    } else { again = true }
                } catch {
                    view.diagramIssue = L10n.string("Diagram analysis failed")
                    view.editingCoordinator?.didApplyStyles()
                    return
                }
                guard again else { return }
                again = false
                next = Self.request(document.io, since: revision, force: self.force)
                self.force = false
            }
        }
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
    func apply(_ patch: [SourceStyleRun], to view: DiagramTextView) {
        guard !view.compositionActive, let storage = view.textStorage else { return }
        let base = style(view.representedPath.lowercased().hasSuffix(".mmd") ? 32 : 0)
        view.sourceTypingAttributes = base; view.defaultParagraphStyle = base[.paragraphStyle] as? NSParagraphStyle
        view.typingAttributes = base
        if storage.length == 0 { runs = []; return }
        guard let head = patch.first, let tail = patch.last else { return }
        let start = ProcessInfo.processInfo.systemUptime
        let lower = head.start, upper = tail.start + tail.length
        let range = NSRange(location: Int(lower), length: Int(upper - lower))
        guard NSMaxRange(range) <= storage.length else { return }
        let initial = runs.isEmpty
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
        // 原始存储只保留统一的正文属性；语义样式在等长的显示段落中生成。
        // 变更通知仅使受影响段落失效，不把样式写进文本或撤销记录。
        view.diagramStorage?.performEditingTransaction {
            if initial { storage.setAttributes(base, range: NSRange(location: 0, length: storage.length)) }
            storage.edited(.editedAttributes, range: range, changeInLength: 0)
        }
        appliedCharacters += range.length; applications += 1
        view.needsLayout = true; view.needsDisplay = true
        view.recordMainWork(since: start)
    }
    func paragraph(_ source: NSAttributedString, range: NSRange, in view: DiagramTextView) -> NSAttributedString {
        let result = NSMutableAttributedString(attributedString: source)
        let marked = view.compositionActive ? view.markedRange() : NSRange(location: NSNotFound, length: 0)
        // setMarkedText 调用原生实现前，组合范围尚未建立，此时完整保留原生属性。
        if view.compositionActive && marked.location == NSNotFound { return result }
        let codeMask: UInt32 = view.representedPath.lowercased().hasSuffix(".mmd") ? 32 : 0
        func apply(_ attributes: [NSAttributedString.Key: Any], _ target: NSRange) {
            let blocked = marked.location == NSNotFound ? NSRange(location: 0, length: 0) : NSIntersectionRange(marked, target)
            if blocked.length == 0 { result.setAttributes(attributes, range: NSRange(location: target.location - range.location, length: target.length)) }
            else {
                if target.location < blocked.location { result.setAttributes(attributes, range: NSRange(location: target.location - range.location, length: blocked.location - target.location)) }
                if NSMaxRange(target) > NSMaxRange(blocked) { result.setAttributes(attributes, range: NSRange(location: NSMaxRange(blocked) - range.location, length: NSMaxRange(target) - NSMaxRange(blocked))) }
            }
        }
        apply(style(codeMask), range)
        overlapping(range) { run, intersection in apply(style(run.mask | codeMask), intersection) }
        if view.isReading {
            for (local, unit) in result.string.utf16.enumerated() where unit == 0xfffc {
                if let attachment = view.inlineMath[range.location + local] {
                    result.addAttribute(.attachment, value: attachment, range: NSRange(location: local, length: 1))
                }
            }
        }
        return result
    }
    func installReading(_ next: [SourceStyleRun], size: Double) {
        fontSize = size
        isReading = true
        attributes = [:]
        runs = zip(next, next.dropFirst()).allSatisfy { pair in pair.0.start <= pair.1.start }
            ? next : next.sorted { $0.start < $1.start }
    }
    func style(_ mask: UInt32) -> [NSAttributedString.Key: Any] {
        if let cached = attributes[mask] { return cached }
        var result = SourceStylePalette.attributes(for: mask, fontSize: fontSize, contrast: contrast)
        if let headingFont = MacTypography.headingFont(for: mask, fontSize: fontSize) {
            result[.font] = headingFont
        }
        result[.paragraphStyle] = MacTypography.paragraphStyle(for: mask, fontSize: fontSize, isReading: isReading)
        attributes[mask] = result
        return result
    }
}
