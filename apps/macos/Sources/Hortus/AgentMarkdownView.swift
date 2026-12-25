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

/// 标准 Markdown 外链安全协议白名单校验（仅放行 http / https / mailto；链接提取统一走 Rust `extractMarkdownLinkAtUtf16`）。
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

/// 原生零 WebView 富文本消息视图：继承共享 `InlineReadingSurfaceView`，复用 `DiagramTextView`、
/// `SourceStyling`、`InlineReadingAssembly`、Callout / 空围栏代码卡与附件管线，水平零缩进齐平于过程/审批细线。
@MainActor
final class AgentMarkdownContentView: InlineReadingSurfaceView {
    private struct HeightCacheKey: Equatable {
        let contentKey: AgentMarkdownCacheKey
        let widthBucket: Int
        let sizeBitPattern: UInt64
        let dark: Bool
        let increasedContrast: Bool
        let layoutVersion: UInt64
    }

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
    private var layoutVersion: UInt64 = 0
    private var cachedHeightKey: HeightCacheKey?
    private var cachedHeightValue: CGFloat = 0

    private var linkTasks: [UUID: Task<Void, Never>] = [:]
    private var tornDown = false

    override var isFlipped: Bool { true }

    override init(frame frameRect: NSRect = .zero) {
        super.init(frame: frameRect)
        clipsToBounds = true
        styling.flushCodeBlockCards = true
        textView.flushCodeBlockCards = true
        textView.textContainerInset = NSSize(width: 0, height: 2)
        textView.onDocumentHeightChange = { [weak self] in
            self?.invalidateMeasuredHeight()
            self?.measureAndReportHeight(dispatchAsync: true)
        }
        textView.embeddedHitsInteractiveElement = { [weak self] event in
            self?.surfaceHitsInteractiveElement(event) ?? false
        }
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
        invalidateMeasuredHeight()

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
        if let key = makeHeightCacheKey(forWidth: targetWidth), key == cachedHeightKey, cachedHeightValue > 0 {
            return cachedHeightValue
        }
        if abs(textView.frame.width - targetWidth) > 0.5 {
            textView.frame.size.width = targetWidth
            textView.textContainer?.containerSize = NSSize(width: targetWidth, height: .greatestFiniteMagnitude)
        }
        let h = computeFullContentHeight(forWidth: targetWidth)
        if abs(h - reportedHeight) > 0.5 {
            reportedHeight = h
        }
        if let key = makeHeightCacheKey(forWidth: targetWidth) {
            cachedHeightKey = key
            cachedHeightValue = h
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
        cachedHeightKey = nil
        cachedHeightValue = 0
        tearDownSurface()
    }

    private func invalidateMeasuredHeight() {
        layoutVersion &+= 1
        cachedHeightKey = nil
    }

    private func makeHeightCacheKey(forWidth width: CGFloat) -> HeightCacheKey? {
        guard let prepared else { return nil }
        return HeightCacheKey(
            contentKey: prepared.cacheKey,
            widthBucket: Int((width * 2.0).rounded()),
            sizeBitPattern: prepared.fontSize.bitPattern,
            dark: prepared.dark,
            increasedContrast: prepared.increasedContrast || DiagramTextView.simulateHighContrast,
            layoutVersion: layoutVersion
        )
    }

    private func cancelInFlightTasks() {
        cancelSurfaceDiagramTasks()
        linkTasks.values.forEach { $0.cancel() }
        linkTasks.removeAll(keepingCapacity: false)
    }

    private func rebuildDocument(prepared: PreparedAgentMarkdown) {
        let info = prepared.info
        _ = installAssembledContent(
            info: info,
            preparedDiagrams: prepared.diagrams,
            fontSize: prepared.fontSize,
            bodyFont: prepared.bodyFont,
            codeFont: prepared.codeFont,
            contrast: prepared.increasedContrast,
            markUnresolvedWikiLinks: true
        )

        textView.onOpenLink = { [weak self] _, target, heading in
            self?.resolveAndOpenDiagramLink(target: target, heading: heading)
        }
        textView.exportRequestProvider = nil
        textView.onToggle = { [weak self] ordinal, id in
            self?.toggleDiagramSubgraph(ordinal: ordinal, id: id)
        }

        let knowledge = KnowledgeMarkupInfo(links: info.links, tags: info.tags)
        installCommonAttachments(
            info: info,
            media: prepared.media,
            math: prepared.math,
            fontSize: prepared.fontSize,
            vaultRoot: prepared.vaultRoot,
            knowledge: knowledge,
            knowledgeVersion: prepared.knowledgeVersion,
            bodyFont: prepared.bodyFont,
            codeFont: prepared.codeFont,
            onOpenTableLink: { [weak self] target, heading in
                self?.openWikilinkFromTable(target: target, heading: heading)
            },
            onShowTag: { [weak self] tag in
                self?.onShowTag?(tag)
            },
            refresh: nil
        )
        textView.install(diagrams)
        textView.reconfigureVisibleFragments()
        if let diagramStorage = textView.diagramStorage {
            textView.textLayoutManager?.invalidateLayout(for: diagramStorage.documentRange)
        }
        textView.needsLayout = true
        textView.needsDisplay = true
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
        let height = measuredHeight(forWidth: width)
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
            self.invalidateMeasuredHeight()
            self.measureAndReportHeight(dispatchAsync: true)
        }
    }

    // MARK: - Click Handling (Wikilinks, Tags, Safe External Links)

    override func handlePrimaryClick(_ event: NSEvent) {
        guard textView.selectedRange().length == 0,
              let position = textView.knowledgeCharacter(at: event) else { return }
        activate(at: position)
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

        if mask.contains(.link),
           let hit = extractMarkdownLinkAtUtf16(text: info.content, utf16Offset: UInt64(source)) {
            if let onOpenSourceLink {
                onOpenSourceLink(hit.destination)
                return true
            }
            if let url = AgentMarkdownLinks.validatedExternalURL(hit.destination) {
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
        guard let info = prepared?.info else { return nil }
        return surfaceSourcePosition(at: position, info: info)
    }
}

#if DEBUG
extension AgentMarkdownContentView {
    var inspectionTextView: DiagramTextView { textView }
    var inspectionStyling: SourceStyling { styling }
    var inspectionCodeBlockCount: Int { styling.codeBlocks.count }
    var inspectionCalloutCount: Int { styling.calloutBlocks.count }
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
