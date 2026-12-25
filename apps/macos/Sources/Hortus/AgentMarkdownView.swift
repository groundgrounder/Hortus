import AppKit
import Foundation
import HortusApple
import HortusCore
import SwiftUI

/// 侧栏 Agent 富文本消息排版参数。
enum AgentMarkdownTypography {
    /// 将正文区字号折算为紧凑协调的侧栏消息字号（默认 15 pt -> 13 pt），确保流式纯文本与富渲染切换零字号跳变。
    nonisolated static func sidebarFontSize(workspaceFontSize: Double) -> Double {
        let clamped = workspaceFontSize.isFinite ? workspaceFontSize : 15.0
        return min(max(clamped - 2.0, 11.0), 22.0)
    }

    #if DEBUG
    nonisolated(unsafe) static var fnv1a64CallCount = 0
    #endif

    /// 64 位 FNV-1a 内容哈希，配合 UTF-8 字节长用于有界渲染缓存键防碰撞。
    nonisolated static func fnv1a64(_ text: String) -> UInt64 {
        #if DEBUG
        fnv1a64CallCount &+= 1
        #endif
        var hash: UInt64 = 0xcbf29ce484222325
        for byte in text.utf8 {
            hash ^= UInt64(byte)
            hash = hash &* 0x100000001b3
        }
        return hash
    }
}

/// 标准 Markdown 外链提取与安全协议白名单校验（仅放行 http / https / mailto）。
enum AgentMarkdownLinks {
    private static let allowedSchemes: Set<String> = ["http", "https", "mailto"]

    nonisolated static func validatedExternalURL(_ raw: String) -> URL? {
        var trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("<") && trimmed.hasSuffix(">") && trimmed.count >= 2 {
            trimmed = String(trimmed.dropFirst().dropLast()).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        guard !trimmed.isEmpty,
              !trimmed.contains(where: { $0.isNewline || $0 == "\0" }),
              let url = URL(string: trimmed),
              let scheme = url.scheme?.lowercased(),
              allowedSchemes.contains(scheme) else {
            return nil
        }
        if scheme == "mailto" {
            let body = String(trimmed.dropFirst("mailto:".count))
            return body.isEmpty ? nil : url
        }
        guard let host = url.host, !host.isEmpty else { return nil }
        return url
    }

    /// 从 Markdown 源文指定 UTF-16 偏移周围提取标准外链 URL（支持 `[label](url)`、`<url>` 与裸链）。
    nonisolated static func extractExternalURL(in source: NSString, around sourceOffset: Int) -> URL? {
        guard source.length > 0, sourceOffset >= 0, sourceOffset < source.length else { return nil }
        let paragraphRange = source.paragraphRange(for: NSRange(location: sourceOffset, length: 0))
        let paragraph = source.substring(with: paragraphRange)
        let localOffset = sourceOffset - paragraphRange.location

        if let url = extractInlineMarkdownLink(in: paragraph as NSString, localOffset: localOffset) {
            return url
        }
        if let url = extractAngleBracketAutolink(in: paragraph as NSString, localOffset: localOffset) {
            return url
        }
        return extractBareURL(in: paragraph as NSString, localOffset: localOffset)
    }

    private nonisolated static func extractInlineMarkdownLink(in text: NSString, localOffset: Int) -> URL? {
        let len = text.length
        var i = 0
        while i < len {
            let ch = text.character(at: i)
            if ch == 0x5C { // '\\'
                i += 2
                continue
            }
            if ch == 0x5B { // '['
                // 跳过 `[[wikilink]]` 与图片 `![alt](src)`
                let isWiki = (i + 1 < len && text.character(at: i + 1) == 0x5B)
                let isImage = (i > 0 && text.character(at: i - 1) == 0x21)
                if isWiki || isImage {
                    i += isWiki ? 2 : 1
                    continue
                }
                var depth = 1
                var j = i + 1
                while j < len && depth > 0 {
                    let c = text.character(at: j)
                    if c == 0x5C {
                        j += 2
                        continue
                    }
                    if c == 0x5B { depth += 1 }
                    else if c == 0x5D { depth -= 1 }
                    if depth > 0 { j += 1 }
                }
                if depth == 0, j + 1 < len, text.character(at: j + 1) == 0x28 { // ']('
                    let destStart = j + 2
                    if let (destEnd, destination) = parseLinkDestination(in: text, from: destStart) {
                        if localOffset >= i && localOffset <= destEnd {
                            return validatedExternalURL(destination)
                        }
                        i = destEnd + 1
                        continue
                    }
                }
            }
            i += 1
        }
        return nil
    }

    private nonisolated static func parseLinkDestination(in text: NSString, from start: Int) -> (endParen: Int, url: String)? {
        let len = text.length
        var p = start
        while p < len {
            let c = text.character(at: p)
            if c == 0x20 || c == 0x09 { p += 1 } else { break }
        }
        guard p < len else { return nil }

        if text.character(at: p) == 0x3C { // '<'
            let urlStart = p + 1
            var q = urlStart
            while q < len && text.character(at: q) != 0x3E && text.character(at: q) != 0x0A {
                q += 1
            }
            guard q < len, text.character(at: q) == 0x3E else { return nil }
            let rawURL = text.substring(with: NSRange(location: urlStart, length: q - urlStart))
            var close = q + 1
            while close < len && text.character(at: close) != 0x29 { close += 1 }
            guard close < len else { return nil }
            return (close, rawURL)
        }

        let urlStart = p
        var parenDepth = 0
        var urlEnd = p
        while p < len {
            let c = text.character(at: p)
            if c == 0x5C && p + 1 < len {
                p += 2
                urlEnd = p
                continue
            }
            if c == 0x28 { // '('
                parenDepth += 1
                p += 1
                urlEnd = p
                continue
            }
            if c == 0x29 { // ')'
                if parenDepth == 0 {
                    let rawURL = text.substring(with: NSRange(location: urlStart, length: urlEnd - urlStart))
                    return (p, rawURL)
                }
                parenDepth -= 1
                p += 1
                urlEnd = p
                continue
            }
            if c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D {
                // URL 后可能跟随可选标题 `"title"`，继续定位闭合 `)`
                let rawURL = text.substring(with: NSRange(location: urlStart, length: urlEnd - urlStart))
                var close = p
                while close < len && text.character(at: close) != 0x29 { close += 1 }
                guard close < len else { return nil }
                return (close, rawURL)
            }
            p += 1
            urlEnd = p
        }
        return nil
    }

    private nonisolated static func extractAngleBracketAutolink(in text: NSString, localOffset: Int) -> URL? {
        let len = text.length
        var left = localOffset
        while left >= 0 {
            let c = text.character(at: left)
            if c == 0x3C { break } // '<'
            if c == 0x3E || c == 0x20 || c == 0x09 || c == 0x0A { return nil }
            left -= 1
        }
        guard left >= 0, text.character(at: left) == 0x3C else { return nil }
        var right = max(localOffset, left + 1)
        while right < len {
            let c = text.character(at: right)
            if c == 0x3E { break } // '>'
            if c == 0x3C || c == 0x20 || c == 0x09 || c == 0x0A { return nil }
            right += 1
        }
        guard right < len, text.character(at: right) == 0x3E else { return nil }
        let inner = text.substring(with: NSRange(location: left + 1, length: right - left - 1))
        return validatedExternalURL(inner)
    }

    private nonisolated static func extractBareURL(in text: NSString, localOffset: Int) -> URL? {
        let len = text.length
        func isStop(_ unit: unichar) -> Bool {
            unit == 0x20 || unit == 0x09 || unit == 0x0A || unit == 0x0D
                || unit == 0x3C || unit == 0x3E || unit == 0x22 || unit == 0x27
        }
        var start = localOffset
        while start > 0 && !isStop(text.character(at: start - 1)) { start -= 1 }
        var end = localOffset
        while end < len && !isStop(text.character(at: end)) { end += 1 }
        guard end > start else { return nil }
        var token = text.substring(with: NSRange(location: start, length: end - start))
        while let last = token.last, [".", ",", ";", ":", ")", "]", "!", "?"].contains(last) {
            token.removeLast()
        }
        return validatedExternalURL(token)
    }
}

/// 纯内存 Agent 富文本渲染缓存键（宽度按 2 pt 分桶，内容用 FNV-1a 64 位哈希 + UTF-8 长度防碰撞）。
struct AgentMarkdownCacheKey: Hashable, Sendable {
    let markdownHash: UInt64
    let markdownUTF8Count: Int
    let vaultRoot: String
    let widthBucket: Int
    let sizeBitPattern: UInt64
    let bodyFont: String?
    let codeFont: String?
    let dark: Bool
    let increasedContrast: Bool
    let knowledgeVersion: Int
}

/// 一次纯内存 Agent 富文本准备请求。
struct AgentMarkdownRequest: Sendable {
    let segmentID: UUID
    let markdown: String
    let vaultRoot: String?
    let vault: VaultHandle?
    let width: Double
    let fontSize: Double
    let bodyFont: String?
    let codeFont: String?
    let dark: Bool
    let increasedContrast: Bool
    let knowledgeVersion: Int
    let diagramService: DiagramService
    let mathService: MathService

    var effectiveWidth: Double {
        max(120.0, width.isFinite ? width : 260.0)
    }

    var cacheKey: AgentMarkdownCacheKey {
        AgentMarkdownCacheKey(
            markdownHash: AgentMarkdownTypography.fnv1a64(markdown),
            markdownUTF8Count: markdown.utf8.count,
            vaultRoot: vaultRoot ?? "",
            widthBucket: Int((effectiveWidth / 2.0).rounded()),
            sizeBitPattern: fontSize.bitPattern,
            bodyFont: bodyFont,
            codeFont: codeFont,
            dark: dark,
            increasedContrast: increasedContrast,
            knowledgeVersion: knowledgeVersion
        )
    }
}

/// 后台纯内存准备就绪的富文本渲染快照（零写盘）。
struct PreparedAgentMarkdown: Sendable {
    let cacheKey: AgentMarkdownCacheKey
    let info: EmbedContentInfo
    let media: [PreparedMedia]
    let math: [PreparedMathBlock]
    let diagrams: [NoteDiagram]
    let requestWidth: Double
    let fontSize: Double
    let bodyFont: String?
    let codeFont: String?
    let dark: Bool
    let increasedContrast: Bool
    let knowledgeVersion: Int
    let vaultRoot: String
}

/// 线程安全有界 LRU 镜像缓存（64 条上限），使 `LazyVStack` 滚动复用可在首帧零闪烁命中已准备快照。
private final class AgentMarkdownHotCache: @unchecked Sendable {
    private static let maxEntries = 64
    private let lock = NSLock()
    private var entries: [AgentMarkdownCacheKey: PreparedAgentMarkdown] = [:]
    private var order: [AgentMarkdownCacheKey] = []
    private var vaultVersions: [String: Int] = [:]

    func lookup(_ key: AgentMarkdownCacheKey, markdown: String) -> PreparedAgentMarkdown? {
        lock.lock()
        defer { lock.unlock() }
        guard let cached = entries[key], cached.info.content == markdown else { return nil }
        order.removeAll { $0 == key }
        order.append(key)
        return cached
    }

    func store(_ value: PreparedAgentMarkdown) {
        lock.lock()
        defer { lock.unlock() }
        let key = value.cacheKey
        entries[key] = value
        order.removeAll { $0 == key }
        order.append(key)
        while order.count > Self.maxEntries {
            let evicted = order.removeFirst()
            entries.removeValue(forKey: evicted)
        }
    }

    func invalidateStaleVault(_ vaultRoot: String, version: Int) {
        guard !vaultRoot.isEmpty else { return }
        lock.lock()
        defer { lock.unlock() }
        if let previous = vaultVersions[vaultRoot], previous != version {
            let stale = order.filter { $0.vaultRoot == vaultRoot && $0.knowledgeVersion != version }
            for key in stale { entries.removeValue(forKey: key) }
            order.removeAll { $0.vaultRoot == vaultRoot && $0.knowledgeVersion != version }
        }
        vaultVersions[vaultRoot] = version
    }

    func clear() {
        lock.lock()
        entries.removeAll(keepingCapacity: false)
        order.removeAll(keepingCapacity: false)
        vaultVersions.removeAll(keepingCapacity: false)
        lock.unlock()
    }

    var count: Int {
        lock.lock()
        defer { lock.unlock() }
        return entries.count
    }
}

/// 纯内存后台 Agent Markdown 准备管线：消费已冻结的 `prepareInlineMarkdown`，零写盘、零 WebView。
actor AgentMarkdownRenderer {
    static let shared = AgentMarkdownRenderer()

    private nonisolated let hotCache = AgentMarkdownHotCache()
    #if DEBUG
    private(set) var prepareCallCount = 0
    private(set) var cacheHitCount = 0
    #endif

    nonisolated func cachedSync(for key: AgentMarkdownCacheKey, markdown: String) -> PreparedAgentMarkdown? {
        hotCache.lookup(key, markdown: markdown)
    }

    nonisolated var cachedCount: Int {
        hotCache.count
    }

    func clearCache() {
        hotCache.clear()
        #if DEBUG
        prepareCallCount = 0
        cacheHitCount = 0
        #endif
    }

    func prepare(_ request: AgentMarkdownRequest) async -> PreparedAgentMarkdown? {
        guard !request.markdown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              request.width > 0,
              !Task.isCancelled else {
            return nil
        }

        let vaultRoot = request.vaultRoot ?? ""
        hotCache.invalidateStaleVault(vaultRoot, version: request.knowledgeVersion)

        let key = request.cacheKey
        #if DEBUG
        prepareCallCount += 1
        #endif
        if let cached = hotCache.lookup(key, markdown: request.markdown) {
            #if DEBUG
            cacheHitCount += 1
            #endif
            return cached
        }

        do {
            let width = request.effectiveWidth
            let info = try prepareInlineMarkdown(
                markdown: request.markdown,
                vault: request.vault,
                width: width,
                size: request.fontSize
            )
            guard !Task.isCancelled else { return nil }

            // 媒体与表格准备：无库时仍完整准备 GFM 表格与格内公式，缺失本地图优雅降级绝不探测工作目录。
            var media: [PreparedMedia] = []
            if !info.media.isEmpty {
                if vaultRoot.isEmpty {
                    let sanitizedBlocks: [MediaBlock] = info.media.map { block in
                        if block.columns.isEmpty && block.imageReason.isEmpty {
                            var copy = block
                            copy.imageReason = "image.missing"
                            return copy
                        }
                        return block
                    }
                    media = await LocalImageCache.shared.prepare(
                        sanitizedBlocks,
                        vault: "",
                        size: request.fontSize,
                        mathService: request.mathService
                    )
                } else {
                    media = await LocalImageCache.shared.prepare(
                        info.media,
                        vault: vaultRoot,
                        size: request.fontSize,
                        mathService: request.mathService
                    )
                }
            }
            guard !Task.isCancelled else { return nil }

            // 行内与块级 KaTeX 公式准备。
            var math: [PreparedMathBlock] = []
            if !info.math.isEmpty {
                math = await request.mathService.prepare(
                    info.math,
                    source: info.content,
                    size: request.fontSize,
                    width: width,
                    displayText: info.text
                )
            }
            guard !Task.isCancelled else { return nil }

            // 原生 Mermaid 图纯内存排版（独立 `agent:` 标识，绝不调用 `rememberDiagram` 写盘）。
            var diagrams: [NoteDiagram] = []
            if !info.diagrams.isEmpty {
                let fingerprint = String(AgentMarkdownTypography.fnv1a64(info.content), radix: 16)
                let identity = "agent:\(request.segmentID.uuidString):\(fingerprint)"
                let rawBlocks = info.diagrams.map { item in
                    NoteDiagram(
                        ordinal: item.ordinal,
                        sourceStart: item.startUtf16,
                        range: NSRange(location: Int(item.startUtf16), length: Int(item.lengthUtf16)),
                        collapsed: [],
                        tailStart: 0,
                        documentIdentity: identity,
                        revision: 1
                    )
                }
                diagrams = await request.diagramService.render(
                    source: info.content,
                    mmd: false,
                    blocks: rawBlocks,
                    width: width,
                    dark: request.dark
                )
            }
            guard !Task.isCancelled else { return nil }

            let prepared = PreparedAgentMarkdown(
                cacheKey: key,
                info: info,
                media: media,
                math: math,
                diagrams: diagrams,
                requestWidth: width,
                fontSize: request.fontSize,
                bodyFont: request.bodyFont,
                codeFont: request.codeFont,
                dark: request.dark,
                increasedContrast: request.increasedContrast,
                knowledgeVersion: request.knowledgeVersion,
                vaultRoot: vaultRoot
            )
            hotCache.store(prepared)
            return prepared
        } catch {
            return nil
        }
    }
}

/// 原生零 WebView 富文本消息视图：复用 `DiagramTextView`、`SourceStyling`、`NoteLayoutFragment`、
/// `CodeSyntaxHighlighter`、`MediaView`、`MathView` 与 `DiagramView`，水平零缩进齐平于过程/审批细线。
@MainActor
final class AgentMarkdownContentView: NSView, @preconcurrency NSTextLayoutManagerDelegate {
    private let textView = DiagramTextView(diagramLayout: true)
    private let styling = SourceStyling()

    var onHeightChange: ((CGFloat, UInt64) -> Void)?
    var onOpenResolvedLink: ((String, String?) -> Void)?
    var onOpenSourceLink: ((String) -> Void)?
    var onOpenWikiLink: ((String, String?) -> Void)?
    var onShowTag: ((String) -> Void)?
    var onShowMessage: ((String) -> Void)?
    var onOpenExternalURL: ((URL) -> Void)?

    private var prepared: PreparedAgentMarkdown?
    private weak var diagramService: DiagramService?
    private var vault: VaultHandle?
    private var activeGeneration: UInt64 = 0
    private var appliedCacheKey: AgentMarkdownCacheKey?
    private var appliedWidth: CGFloat = 0
    private var reportedHeight: CGFloat = 0

    private var displayRanges: [NSRange] = []
    private var fallbackBlocks: Set<Int> = []
    private var diagrams: [NoteDiagram] = []
    private var pendingCollapses: [UInt32: Set<String>] = [:]
    private var diagramTasks: [UInt32: Task<Void, Never>] = [:]
    private var linkTasks: [UUID: Task<Void, Never>] = [:]
    private var tornDown = false

    override var isFlipped: Bool { true }

    override init(frame frameRect: NSRect = .zero) {
        super.init(frame: frameRect)
        clipsToBounds = true
        styling.flushCodeBlockCards = true

        textView.isReading = true
        textView.isEmbedded = true
        textView.flushCodeBlockCards = true
        textView.isEditable = false
        textView.isSelectable = true
        textView.drawsBackground = false
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.lineFragmentPadding = 0
        textView.textContainerInset = NSSize(width: 0, height: 2)
        textView.frame = CGRect(x: 0, y: 0, width: max(120, frameRect.width), height: 1)
        textView.autoresizingMask = [.width]
        textView.sourceStyling = styling
        textView.textLayoutManager?.delegate = self
        textView.onDocumentHeightChange = { [weak self] in
            self?.measureAndReportHeight(dispatchAsync: true)
        }
        textView.embeddedHitsInteractiveElement = { [weak self] event in
            self?.hitsInteractiveElement(event) ?? false
        }
        addSubview(textView)

        let click = NSClickGestureRecognizer(target: self, action: #selector(handleClick(_:)))
        click.delaysPrimaryMouseButtonEvents = false
        click.delegate = self
        textView.addGestureRecognizer(click)
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    func apply(
        prepared: PreparedAgentMarkdown,
        width: CGFloat,
        diagramService: DiagramService,
        vault: VaultHandle?,
        generation: UInt64
    ) {
        guard !tornDown else { return }
        let targetWidth = max(120, width.isFinite ? width : CGFloat(prepared.requestWidth))
        self.diagramService = diagramService
        self.vault = vault
        self.activeGeneration = generation

        if appliedCacheKey == prepared.cacheKey && abs(appliedWidth - targetWidth) <= 0.5 {
            measureAndReportHeight(dispatchAsync: true)
            return
        }

        cancelInFlightTasks()
        self.prepared = prepared
        self.appliedCacheKey = prepared.cacheKey
        self.appliedWidth = targetWidth
        self.pendingCollapses.removeAll(keepingCapacity: false)

        textView.bodyFontSize = prepared.fontSize
        textView.bodyFontFamily = prepared.bodyFont
        textView.codeFontFamily = prepared.codeFont
        let desiredContrast = prepared.increasedContrast
            || DiagramTextView.simulateHighContrast
        if textView.contrastForInspection != desiredContrast {
            textView.contrastForInspection = desiredContrast
        }
        textView.textContainerInset = NSSize(width: 0, height: 2)
        textView.frame.size.width = targetWidth
        textView.textContainer?.containerSize = NSSize(width: targetWidth, height: .greatestFiniteMagnitude)

        rebuildDocument(prepared: prepared)
        measureAndReportHeight(dispatchAsync: true)
    }

    func measuredHeight(forWidth width: CGFloat) -> CGFloat {
        guard !tornDown, prepared != nil else { return max(20, reportedHeight) }
        let targetWidth = max(120, width.isFinite ? width : max(120, appliedWidth))
        if abs(textView.frame.width - targetWidth) > 0.5 {
            textView.frame.size.width = targetWidth
            textView.textContainer?.containerSize = NSSize(width: targetWidth, height: .greatestFiniteMagnitude)
        }
        let h = computeFullContentHeight(forWidth: targetWidth)
        if abs(h - reportedHeight) > 0.5 {
            reportedHeight = h
        }
        return h
    }

    func tearDown() {
        guard !tornDown else { return }
        tornDown = true
        cancelInFlightTasks()
        onHeightChange = nil
        onOpenResolvedLink = nil
        onOpenSourceLink = nil
        onOpenWikiLink = nil
        onShowTag = nil
        onShowMessage = nil
        onOpenExternalURL = nil
        diagramService = nil
        vault = nil
        prepared = nil
        diagrams = []
        displayRanges = []
        fallbackBlocks = []
        pendingCollapses = [:]
        textView.onDocumentHeightChange = nil
        textView.tearDownForRemoval()
    }

    private func cancelInFlightTasks() {
        diagramTasks.values.forEach { $0.cancel() }
        diagramTasks.removeAll(keepingCapacity: false)
        linkTasks.values.forEach { $0.cancel() }
        linkTasks.removeAll(keepingCapacity: false)
    }

    private func rebuildDocument(prepared: PreparedAgentMarkdown) {
        let info = prepared.info
        let source = info.content as NSString
        let display = NSMutableString(string: info.text)
        let hasProperties = info.text.hasPrefix("\u{e000}")

        displayRanges = []
        displayRanges.reserveCapacity(info.blocks.count)
        fallbackBlocks = []
        diagrams = []

        let unresolvedRanges: [Range<Int>] = info.links.compactMap {
            guard !$0.inDiagram, !$0.attachment, $0.resolvedPath == nil else { return nil }
            let start = Int($0.startUtf16)
            return start..<(start + Int($0.lengthUtf16))
        }

        var runs: [SourceStyleRun] = []
        var ordinal: UInt32 = 0
        var shift = 0
        var labelDeltas = [Int](repeating: 0, count: info.blocks.count)

        for (index, block) in info.blocks.enumerated() {
            let original = NSRange(location: Int(block.displayStart) + shift, length: Int(block.displayLength))
            var range = original
            var labelDelta = 0

            if block.diagram {
                ordinal += 1
                if var diagram = prepared.diagrams.first(where: { $0.ordinal == ordinal }), diagram.prepared != nil {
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
                    shift += range.length - original.length
                    fallbackBlocks.insert(index)
                }
            } else if hasProperties && block.displayStart == 0 && original.location < display.length {
                let label = L10n.string("Properties")
                labelDelta = (label as NSString).length - 1
                display.replaceCharacters(in: NSRange(location: original.location, length: 1), with: label)
                range.length += labelDelta
                shift += labelDelta
                labelDeltas[index] = labelDelta
            }

            displayRanges.append(range)

            if fallbackBlocks.contains(index) {
                runs.append(SourceStyleRun(
                    start: UInt64(range.location),
                    length: UInt64(range.length),
                    mask: SourceStyleMask.codeBlock.rawValue
                ))
            } else {
                for run in block.runs {
                    var start = Int(run.start)
                    var length = Int(run.length)
                    if labelDelta != 0 {
                        if start == 0 && run.mask == SourceStyleMask.frontmatter.rawValue {
                            length += labelDelta
                        } else if start >= 1 {
                            start += labelDelta
                        }
                    }
                    guard length > 0 else { continue }
                    var mask = SourceStyleMask(rawValue: run.mask)
                    if mask.contains(.wiki) {
                        let sourceStart = Int(block.sourceStartUtf16 + run.sourceStartUtf16)
                        if unresolvedRanges.contains(where: { $0.contains(sourceStart) }) {
                            mask.insert(.unresolved)
                        }
                    }
                    runs.append(SourceStyleRun(
                        start: UInt64(range.location + start),
                        length: UInt64(length),
                        mask: mask.rawValue
                    ))
                }
            }
        }

        let codeBlocks = buildCodeBlockDescriptors(
            info: info,
            sourceText: source,
            displayRanges: displayRanges,
            fallbackBlocks: fallbackBlocks,
            labelDeltas: labelDeltas
        )

        styling.installReading(
            runs,
            size: prepared.fontSize,
            bodyFont: prepared.bodyFont,
            codeFont: prepared.codeFont,
            contrast: prepared.increasedContrast
        )
        styling.installReadingCodeBlocks(codeBlocks)
        styling.installReadingCallouts([])

        textView.clearAttachedContent()
        textView.textStorage?.setAttributedString(
            NSAttributedString(string: display as String, attributes: styling.style(0))
        )
        textView.sourceUTF16Length = display.length

        textView.onOpenLink = { [weak self] _, target, heading in
            self?.resolveAndOpenDiagramLink(target: target, heading: heading)
        }
        textView.exportRequestProvider = nil
        textView.onToggle = { [weak self] ordinal, id in
            self?.toggleDiagramSubgraph(ordinal: ordinal, id: id)
        }

        installAttachments(prepared: prepared)
        textView.install(diagrams)
        textView.reconfigureVisibleFragments()
        if let diagramStorage = textView.diagramStorage {
            textView.textLayoutManager?.invalidateLayout(for: diagramStorage.documentRange)
        }
        textView.needsLayout = true
        textView.needsDisplay = true
    }

    /// 复用 `ReadingText` 同源围栏代码块描述符提取，使代码块获得词法着色、语言头与复制按钮。
    private func buildCodeBlockDescriptors(
        info: EmbedContentInfo,
        sourceText: NSString,
        displayRanges: [NSRange],
        fallbackBlocks: Set<Int>,
        labelDeltas: [Int]
    ) -> [CodeBlockDescriptor] {
        var found: [CodeBlockDescriptor] = []
        for (index, block) in info.blocks.enumerated() where !block.diagram && !fallbackBlocks.contains(index) {
            guard index < displayRanges.count, displayRanges[index].length > 0 else { continue }
            let blockDisplayStart = displayRanges[index].location
            let labelDelta = index < labelDeltas.count ? labelDeltas[index] : 0
            var runIdx = 0
            let blockRuns = block.runs

            while runIdx < blockRuns.count {
                let firstRun = blockRuns[runIdx]
                guard SourceStyleMask(rawValue: firstRun.mask).contains(.codeBlock) else {
                    runIdx += 1
                    continue
                }
                let runSourceStart = Int(block.sourceStartUtf16 + firstRun.sourceStartUtf16)
                let openLine = CodeSyntaxHighlighter.findOpeningFenceLine(
                    in: sourceText,
                    blockStart: Int(block.sourceStartUtf16),
                    bodyStart: runSourceStart
                )
                let openInfo = openLine.flatMap { CodeSyntaxHighlighter.parseOpeningFence(line: $0.line) }
                var groupEnd = runIdx + 1
                var prevRunSourceEnd = min(
                    sourceText.length,
                    Int(block.sourceStartUtf16 + firstRun.sourceStartUtf16 + firstRun.sourceLengthUtf16)
                )
                while groupEnd < blockRuns.count,
                      SourceStyleMask(rawValue: blockRuns[groupEnd].mask).contains(.codeBlock) {
                    let currRun = blockRuns[groupEnd]
                    let currRunSourceStart = min(
                        sourceText.length,
                        Int(block.sourceStartUtf16 + currRun.sourceStartUtf16)
                    )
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
                        min(
                            sourceText.length,
                            Int(block.sourceStartUtf16 + currRun.sourceStartUtf16 + currRun.sourceLengthUtf16)
                        )
                    )
                    groupEnd += 1
                }
                runIdx = groupEnd

                let lastRun = blockRuns[groupEnd - 1]
                let rawStart = Int(firstRun.start)
                let rawEnd = Int(lastRun.start + lastRun.length)
                let dispLocalStart = rawStart + (rawStart > 0 ? labelDelta : 0)
                let dispLocalEnd = rawEnd + (rawEnd > 0 ? labelDelta : 0)
                guard dispLocalEnd > dispLocalStart else { continue }
                let dispRange = NSRange(
                    location: blockDisplayStart + dispLocalStart,
                    length: dispLocalEnd - dispLocalStart
                )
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
        }
        return found.sorted { $0.bodyRange.location < $1.bodyRange.location }
    }

    private func displayRange(start: UInt64, length: UInt64) -> NSRange? {
        guard let info = prepared?.info,
              let index = info.blocks.firstIndex(where: {
                  start >= $0.displayStart && start < $0.displayStart + $0.displayLength
              }),
              !fallbackBlocks.contains(index),
              index < displayRanges.count else {
            return nil
        }
        let location = displayRanges[index].location + Int(start - info.blocks[index].displayStart)
        guard location >= 0, location + Int(length) <= textView.sourceUTF16Length else { return nil }
        return NSRange(location: location, length: Int(length))
    }

    private func installAttachments(prepared: PreparedAgentMarkdown) {
        let available = Double(textView.layoutContentWidth)
        let info = prepared.info
        let knowledge = KnowledgeMarkupInfo(links: info.links, tags: info.tags)

        let mediaItems = prepared.media.compactMap { item -> NoteMedia? in
            guard let range = displayRange(
                start: item.block.displayStart,
                length: item.block.displayLength
            ) else { return nil }
            return NoteMedia(range: range, prepared: item)
        }
        textView.installMedia(
            mediaItems,
            width: available,
            size: prepared.fontSize,
            vault: prepared.vaultRoot,
            knowledge: knowledge,
            knowledgeVersion: prepared.knowledgeVersion,
            bodyFont: prepared.bodyFont,
            codeFont: prepared.codeFont,
            onOpenLink: { [weak self] target, heading in
                self?.openWikilinkFromTable(target: target, heading: heading)
            },
            onShowTag: { [weak self] tag in
                self?.onShowTag?(tag)
            },
            refresh: {}
        )

        let formulas = prepared.math.compactMap { item -> NoteMath? in
            guard let range = displayRange(
                start: item.block.displayStart,
                length: item.block.displayLength
            ) else { return nil }
            return NoteMath(range: range, prepared: item, offset: range.location)
        }
        textView.installInlineMath(
            formulas.filter { !$0.prepared.block.block },
            width: available,
            size: prepared.fontSize,
            replacing: NSRange(location: 0, length: textView.sourceUTF16Length)
        )
        textView.invalidateInlineMath()
        textView.installMath(formulas, width: available, size: prepared.fontSize)
        textView.installFormulaAccessibility(formulas)
    }

    private func computeFullContentHeight(forWidth width: CGFloat) -> CGFloat {
        guard let manager = textView.textLayoutManager, let content = manager.textContentManager else {
            return max(20, textView.frame.height)
        }
        let targetWidth = max(120, width)
        if abs(textView.frame.width - targetWidth) > 0.5 {
            textView.frame.size.width = targetWidth
        }
        manager.ensureLayout(for: content.documentRange)
        let insetY = textView.textContainerInset.height * 2
        var height = ceil(manager.usageBoundsForTextContainer.maxY + insetY)
        if let lastDiagram = diagrams.last,
           NSMaxRange(lastDiagram.range) == textView.sourceUTF16Length,
           let view = textView.diagramViews[lastDiagram.ordinal],
           view.frame.maxY > 0 {
            height = max(height, ceil(view.frame.maxY + textView.textContainerInset.height))
        }
        height = max(20, height)
        if abs(textView.frame.width - targetWidth) > 0.5 || abs(textView.frame.height - height) > 0.5 {
            textView.frame = CGRect(x: 0, y: 0, width: targetWidth, height: height)
        }
        textView.layoutSubtreeIfNeeded()
        return height
    }

    private func measureAndReportHeight(dispatchAsync: Bool) {
        guard !tornDown, prepared != nil else { return }
        let width = max(120, bounds.width > 0.5 ? bounds.width : appliedWidth)
        let height = computeFullContentHeight(forWidth: width)
        guard abs(height - reportedHeight) > 0.5 else { return }
        reportedHeight = height
        let generation = activeGeneration
        if dispatchAsync {
            DispatchQueue.main.async { [weak self] in
                guard let self, !self.tornDown, self.activeGeneration == generation else { return }
                self.onHeightChange?(height, generation)
            }
        } else {
            onHeightChange?(height, generation)
        }
    }

    override func layout() {
        super.layout()
        guard !tornDown, bounds.width > 0.5 else { return }
        if abs(textView.frame.width - bounds.width) > 0.5 {
            textView.frame.size.width = bounds.width
            textView.textContainer?.containerSize = NSSize(width: bounds.width, height: .greatestFiniteMagnitude)
            textView.needsLayout = true
        }
        if textView.frame.height < bounds.height - 0.5 {
            textView.frame.size.height = bounds.height
        }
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

    // MARK: - In-Memory Mermaid Subgraph Collapse

    private func toggleDiagramSubgraph(ordinal: UInt32, id: String) {
        guard let block = diagrams.first(where: { $0.ordinal == ordinal }) else { return }
        var collapsed = pendingCollapses[ordinal] ?? block.collapsed
        if collapsed.contains(id) { collapsed.remove(id) } else { collapsed.insert(id) }
        pendingCollapses[ordinal] = collapsed
        rerenderDiagramInMemory(block)
    }

    private func rerenderDiagramInMemory(_ diagram: NoteDiagram) {
        guard let prepared, let diagramService else { return }
        var block = diagram
        let ordinal = block.ordinal
        block.collapsed = pendingCollapses[ordinal] ?? diagram.collapsed
        let width = Double(textView.layoutContentWidth)
        let source = prepared.info.content
        let dark = prepared.dark
        diagramTasks[ordinal]?.cancel()
        diagramTasks[ordinal] = Task { [weak self] in
            let rendered = await diagramService.render(
                source: source,
                mmd: false,
                blocks: [block],
                width: width,
                dark: dark
            )
            guard !Task.isCancelled, let self, !self.tornDown,
                  let index = self.diagrams.firstIndex(where: { $0.ordinal == ordinal }) else { return }
            self.diagramTasks[ordinal] = nil
            self.pendingCollapses[ordinal] = nil
            guard let result = rendered.first, result.reason == nil, result.prepared != nil else { return }
            self.diagrams[index] = result
            self.textView.install(self.diagrams)
            self.measureAndReportHeight(dispatchAsync: true)
        }
    }

    // MARK: - Click Handling (Wikilinks, Tags, Safe External Links)

    @objc private func handleClick(_ recognizer: NSClickGestureRecognizer) {
        guard let event = NSApp.currentEvent, event.clickCount == 1 else { return }
        let point = textView.convert(event.locationInWindow, from: nil)
        if textView.codeCopyButtons.values.contains(where: { !$0.isHidden && $0.frame.contains(point) }) {
            return
        }
        guard textView.selectedRange().length == 0,
              let position = textView.knowledgeCharacter(at: event) else { return }
        activate(at: position)
    }

    private func hitsInteractiveElement(_ event: NSEvent) -> Bool {
        let point = textView.convert(event.locationInWindow, from: nil)
        if textView.codeCopyButtons.values.contains(where: { !$0.isHidden && $0.frame.contains(point) }) {
            return true
        }
        guard let position = textView.knowledgeCharacter(at: event) else { return false }
        let mask = SourceStyleMask(rawValue: styling.mask(at: position))
        return mask.containsAny([.wiki, .link, .tag])
    }

    @discardableResult
    func activate(at position: Int) -> Bool {
        guard let info = prepared?.info,
              let source = sourcePosition(at: position) else { return false }
        let mask = SourceStyleMask(rawValue: styling.mask(at: position))

        if mask.contains(.wiki),
           let link = info.links.first(where: {
               !$0.inDiagram
                   && UInt64(source) >= $0.startUtf16
                   && UInt64(source) < $0.startUtf16 + $0.lengthUtf16
           }) {
            if let onOpenWikiLink {
                onOpenWikiLink(link.target, link.heading)
                return true
            }
            if let path = link.resolvedPath {
                onOpenResolvedLink?(path, link.heading)
            } else if link.resolutionKind == "ambiguous" {
                onShowMessage?(L10n.string(
                    "Several notes match “%@”: %@",
                    link.target,
                    link.candidates.prefix(3).joined(separator: ", ")
                ))
            } else {
                onShowMessage?(L10n.string("No note found for “%@”", link.target))
            }
            return true
        }

        if mask.contains(.tag),
           let tag = info.tags.first(where: {
               UInt64(source) >= $0.startUtf16
                   && UInt64(source) < $0.startUtf16 + $0.lengthUtf16
           }) {
            onShowTag?(tag.tag)
            return true
        }

        if mask.contains(.link) {
            if let hit = extractMarkdownLinkAtUtf16(text: info.content, utf16Offset: UInt64(source)) {
                if let onOpenSourceLink {
                    onOpenSourceLink(hit.destination)
                    return true
                }
                if let url = AgentMarkdownLinks.validatedExternalURL(hit.destination) {
                    onOpenExternalURL?(url)
                    return true
                }
            }
            if let url = AgentMarkdownLinks.extractExternalURL(in: info.content as NSString, around: source) {
                onOpenExternalURL?(url)
                return true
            }
        }

        return false
    }

    private func openWikilinkFromTable(target: String, heading: String?) {
        if let info = prepared?.info,
           let matched = info.links.first(where: {
               !$0.inDiagram && !$0.attachment
                   && $0.target.caseInsensitiveCompare(target) == .orderedSame
                   && ($0.heading?.caseInsensitiveCompare(heading ?? "") == .orderedSame
                       || ($0.heading == nil && heading == nil))
           }) {
            if let path = matched.resolvedPath {
                onOpenResolvedLink?(path, matched.heading)
            } else if matched.resolutionKind == "ambiguous" {
                onShowMessage?(L10n.string(
                    "Several notes match “%@”: %@",
                    matched.target,
                    matched.candidates.prefix(3).joined(separator: ", ")
                ))
            } else {
                onShowMessage?(L10n.string("No note found for “%@”", matched.target))
            }
            return
        }
        resolveAndOpenDiagramLink(target: target, heading: heading)
    }

    private func resolveAndOpenDiagramLink(target: String, heading: String?) {
        guard let vault else {
            onShowMessage?(L10n.string("No note found for “%@”", target))
            return
        }
        let taskID = UUID()
        linkTasks[taskID] = Task { [weak self] in
            let resolved = await Task.detached {
                vault.resolveLink(sourcePath: "__agent_msg__.md", rawTarget: target)
            }.value
            guard !Task.isCancelled, let self, !self.tornDown else { return }
            self.linkTasks.removeValue(forKey: taskID)
            if let path = resolved.resolvedPath {
                self.onOpenResolvedLink?(path, heading)
            } else if resolved.resolutionKind == "ambiguous" {
                self.onShowMessage?(L10n.string(
                    "Several notes match “%@”: %@",
                    target,
                    resolved.candidates.prefix(3).joined(separator: ", ")
                ))
            } else {
                self.onShowMessage?(L10n.string("No note found for “%@”", target))
            }
        }
    }

    func sourcePosition(at position: Int) -> Int? {
        guard let info = prepared?.info,
              let index = displayRanges.firstIndex(where: { NSLocationInRange(position, $0) }) else {
            return nil
        }
        let block = info.blocks[index]
        let local = position - displayRanges[index].location
        if fallbackBlocks.contains(index) {
            return Int(block.sourceStartUtf16) + local
        }
        guard let run = block.runs.first(where: {
            local >= Int($0.start) && local < Int($0.start + $0.length)
        }) else {
            return Int(block.sourceStartUtf16)
        }
        let base = Int(block.sourceStartUtf16 + run.sourceStartUtf16)
        if run.sourceLengthUtf16 == run.length {
            return base + (local - Int(run.start))
        }
        return base
    }
}

extension AgentMarkdownContentView: NSGestureRecognizerDelegate {
    func gestureRecognizer(
        _ gestureRecognizer: NSGestureRecognizer,
        shouldRecognizeSimultaneouslyWith other: NSGestureRecognizer
    ) -> Bool {
        true
    }
}

#if DEBUG
extension AgentMarkdownContentView {
    var inspectionTextView: DiagramTextView { textView }
    var inspectionStyling: SourceStyling { styling }
    var inspectionCodeBlockCount: Int { styling.codeBlocks.count }
    var inspectionMediaCount: Int { textView.mediaViews.count }
    var inspectionMathCount: Int { textView.mathViews.count + textView.inlineMath.count }
    var inspectionDiagramCount: Int { textView.diagramViews.count }
    var inspectionHasTable: Bool { textView.mediaBlocks.contains { !$0.prepared.block.columns.isEmpty } }
    var inspectionText: String { textView.string }
}
#endif

/// SwiftUI 桥接封装：经 `sizeThatFits` 与世代令牌高度回调将原生富文本高度稳定同步至外层 `ScrollView`。
struct AgentMarkdownRepresentable: NSViewRepresentable {
    let prepared: PreparedAgentMarkdown
    let width: CGFloat
    let diagramService: DiagramService
    let vault: VaultHandle?
    let generation: UInt64
    let onHeightChange: (CGFloat, UInt64) -> Void
    let onOpenResolvedLink: (String, String?) -> Void
    var onOpenSourceLink: ((String) -> Void)? = nil
    var onOpenWikiLink: ((String, String?) -> Void)? = nil
    let onShowTag: (String) -> Void
    let onShowMessage: (String) -> Void
    let onOpenExternalURL: (URL) -> Void

    func makeNSView(context: Context) -> AgentMarkdownContentView {
        let view = AgentMarkdownContentView(frame: CGRect(x: 0, y: 0, width: max(120, width), height: 24))
        bindCallbacks(to: view)
        view.apply(
            prepared: prepared,
            width: width,
            diagramService: diagramService,
            vault: vault,
            generation: generation
        )
        return view
    }

    func updateNSView(_ nsView: AgentMarkdownContentView, context: Context) {
        bindCallbacks(to: nsView)
        nsView.apply(
            prepared: prepared,
            width: width,
            diagramService: diagramService,
            vault: vault,
            generation: generation
        )
    }

    func sizeThatFits(
        _ proposal: ProposedViewSize,
        nsView: AgentMarkdownContentView,
        context: Context
    ) -> CGSize? {
        let proposedWidth = proposal.width.map { max(120, $0) } ?? max(120, width)
        let height = nsView.measuredHeight(forWidth: proposedWidth)
        return CGSize(width: proposedWidth, height: max(20, height))
    }

    static func dismantleNSView(_ nsView: AgentMarkdownContentView, coordinator: ()) {
        nsView.tearDown()
    }

    private func bindCallbacks(to view: AgentMarkdownContentView) {
        view.onHeightChange = onHeightChange
        view.onOpenResolvedLink = onOpenResolvedLink
        view.onOpenSourceLink = onOpenSourceLink
        view.onOpenWikiLink = onOpenWikiLink
        view.onShowTag = onShowTag
        view.onShowMessage = onShowMessage
        view.onOpenExternalURL = onOpenExternalURL
    }
}

/// 助手回复正文独立槽位：
/// - 流式输出期间（`segment.isStreaming == true`）保持轻量透明可选文本，杜绝半截语法抖动；
/// - 封口后经纯内存后台管线准备并原子切换为原生富文本（代码块 / 公式 / Mermaid / 表格 / 双链 / 标签 / 外链），
///   失败或空正文平滑回退轻量可选文本。
struct AgentMessageBodyView: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let segment: AgentAssistantSegment
    let vault: VaultHandle?
    let vaultRoot: String?
    let knowledgeVersion: Int

    @State private var availableWidth: CGFloat = 260
    @State private var prepared: PreparedAgentMarkdown?
    @State private var measuredHeight: CGFloat = 0
    @State private var prepareGeneration: UInt64 = 0

    private var dark: Bool { colorScheme == .dark }
    private var increasedContrast: Bool { contrast == .increased }
    private var sidebarFontSize: Double {
        AgentMarkdownTypography.sidebarFontSize(workspaceFontSize: workspace.fontSize)
    }

    struct PrepareTrigger: Equatable {
        let segmentID: UUID
        let isStreaming: Bool
        let cacheKey: AgentMarkdownCacheKey?
    }

    private var currentRequest: AgentMarkdownRequest {
        AgentMarkdownRequest(
            segmentID: segment.id,
            markdown: segment.text,
            vaultRoot: vaultRoot,
            vault: vault,
            width: Double(max(120, availableWidth)),
            fontSize: sidebarFontSize,
            bodyFont: workspace.bodyFont,
            codeFont: workspace.codeFont,
            dark: dark,
            increasedContrast: increasedContrast,
            knowledgeVersion: knowledgeVersion,
            diagramService: workspace.diagrams,
            mathService: .shared
        )
    }

    static func makePrepareTrigger(
        segment: AgentAssistantSegment,
        requestProvider: () -> AgentMarkdownRequest
    ) -> PrepareTrigger {
        // 流式增量期间跳过 fnv1a64(segment.text) 全文哈希，避免主线程 O(L²) 浪费。
        guard !segment.isStreaming,
              !segment.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return PrepareTrigger(segmentID: segment.id, isStreaming: segment.isStreaming, cacheKey: nil)
        }
        return PrepareTrigger(segmentID: segment.id, isStreaming: false, cacheKey: requestProvider().cacheKey)
    }

    private var prepareTrigger: PrepareTrigger {
        Self.makePrepareTrigger(segment: segment, requestProvider: { currentRequest })
    }

    private var activePrepared: PreparedAgentMarkdown? {
        guard !segment.isStreaming,
              !segment.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        let key = currentRequest.cacheKey
        if let prepared, prepared.cacheKey == key, prepared.info.content == segment.text {
            return prepared
        }
        if let cached = AgentMarkdownRenderer.shared.cachedSync(for: key, markdown: segment.text) {
            return cached
        }
        // 热重排（主题/字体/改宽）期间保留上一次有效富渲染快照，直至新快照就绪后原子切换，消除闪烁回退。
        if let prepared, prepared.info.content == segment.text {
            return prepared
        }
        return nil
    }

    var body: some View {
        Group {
            if let ready = activePrepared {
                AgentMarkdownRepresentable(
                    prepared: ready,
                    width: max(120, availableWidth),
                    diagramService: workspace.diagrams,
                    vault: vault,
                    generation: prepareGeneration,
                    onHeightChange: { nextHeight, gen in
                        guard gen == prepareGeneration, abs(nextHeight - measuredHeight) > 0.5 else { return }
                        measuredHeight = nextHeight
                    },
                    onOpenResolvedLink: { path, heading in
                        workspace.openResolvedLink(path: path, heading: heading)
                    },
                    onOpenSourceLink: { rawLink in
                        workspace.openSourceLink(source: "", rawLink: rawLink)
                    },
                    onOpenWikiLink: { target, heading in
                        workspace.openLink(source: "__agent_msg__.md", target: target, heading: heading)
                    },
                    onShowTag: { tag in
                        workspace.showTag(tag)
                    },
                    onShowMessage: { message in
                        workspace.showKnowledgeMessage(message)
                    },
                    onOpenExternalURL: { url in
                        NSWorkspace.shared.open(url)
                    }
                )
                .frame(maxWidth: .infinity, minHeight: max(20, measuredHeight), alignment: .leading)
            } else {
                Text(segment.text)
                    .font(Font(AppFonts.bodyFont(family: workspace.bodyFont, size: sidebarFontSize)))
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: CGFloat.self) { proxy in
            proxy.size.width
        } action: { _, width in
            guard width.isFinite, width > 1 else { return }
            let clamped = max(120, floor(width))
            if abs(clamped - availableWidth) > 1.0 {
                availableWidth = clamped
            }
        }
        .task(id: prepareTrigger) {
            guard !segment.isStreaming else {
                prepared = nil
                measuredHeight = 0
                return
            }
            guard !segment.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                prepared = nil
                measuredHeight = 0
                return
            }
            prepareGeneration &+= 1
            let token = prepareGeneration
            let request = currentRequest
            if let cached = AgentMarkdownRenderer.shared.cachedSync(for: request.cacheKey, markdown: request.markdown) {
                prepared = cached
                return
            }
            let result = await AgentMarkdownRenderer.shared.prepare(request)
            guard !Task.isCancelled, prepareGeneration == token else { return }
            if let result {
                prepared = result
            } else {
                prepared = nil
                measuredHeight = 0
            }
        }
    }
}
