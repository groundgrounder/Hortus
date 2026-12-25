import AppKit
import HortusCore
import HortusApple
import ImageIO
import Quartz

private struct TableCellLink {
    let range: NSRange
    let target: String
    let heading: String?
    let broken: Bool
}

private struct TableCellTag {
    let range: NSRange
    let tag: String
}

private final class TableCellAccessibilityElement: NSAccessibilityElement {
    private let frameProvider: @MainActor @Sendable () -> NSRect

    @MainActor init(owner: TableCanvas, row: Int, column: Int, label: String) {
        frameProvider = { [weak owner] in
            guard let owner, let window = owner.window else { return .zero }
            let rect = owner.cellFrame(row: row, column: column)
            guard !rect.isEmpty else { return .zero }
            return window.convertToScreen(owner.convert(rect, to: nil))
        }
        super.init()
        setAccessibilityParent(owner)
        setAccessibilityRole(.cell)
        setAccessibilityLabel(label)
        setAccessibilityRowIndexRange(NSRange(location: row, length: 1))
        setAccessibilityColumnIndexRange(NSRange(location: column, length: 1))
    }

    override func accessibilityFrame() -> NSRect {
        let provider = frameProvider
        return MainActor.assumeIsolated { provider() }
    }
}

/// 表格行底色、8 pt 连续圆角外框与分隔线样式（浅/深及增强对比度自适应）。
enum TableVisualStyle {
    static let cornerRadius: CGFloat = 8.0
    static let outerBorderWidth: CGFloat = 0.5
    static let increasedContrastOuterBorderWidth: CGFloat = 0.85

    static func headerFillColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        let alpha: CGFloat = increasedContrast ? (dark ? 0.13 : 0.095) : (dark ? 0.068 : 0.048)
        return NSColor.labelColor.withAlphaComponent(alpha)
    }

    static func evenRowFillColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        let alpha: CGFloat = increasedContrast ? (dark ? 0.065 : 0.046) : (dark ? 0.032 : 0.022)
        return NSColor.labelColor.withAlphaComponent(alpha)
    }

    static func headerDividerColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        if increasedContrast {
            return NSColor.secondaryLabelColor.withAlphaComponent(0.65)
        }
        return NSColor.labelColor.withAlphaComponent(dark ? 0.16 : 0.12)
    }

    static func bodyDividerColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        if increasedContrast {
            return NSColor.secondaryLabelColor.withAlphaComponent(0.42)
        }
        return NSColor.labelColor.withAlphaComponent(dark ? 0.09 : 0.07)
    }

    static func outerBorderColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        if increasedContrast {
            return NSColor.labelColor.withAlphaComponent(dark ? 0.38 : 0.30)
        }
        return NSColor.labelColor.withAlphaComponent(dark ? 0.15 : 0.11)
    }

    static let headerDividerWidth: CGFloat = 1.0
    static let bodyDividerWidth: CGFloat = 0.5
}

/// 按规范路径共享去重的后台文件系统监听中心：
/// - 同一目录/文件下的多张 `MediaView` 仅持有唯一后台 `DispatchSourceFileSystemObject` 与文件描述符；
/// - `open(..., O_EVTONLY)` 与事件派发全部在专用后台队列执行，不阻塞 `@MainActor`；
/// - 最后一个订阅者退订后自动取消 `DispatchSource` 并关闭描述符。
final class MediaFileWatchHub: @unchecked Sendable {
    static let shared = MediaFileWatchHub()

    struct Subscription: Sendable {
        let path: String
        let token: UUID
    }

    private struct WatchEntry {
        var source: DispatchSourceFileSystemObject?
        var mask: DispatchSource.FileSystemEvent
        var handlers: [UUID: @MainActor @Sendable () -> Void]
    }

    private let queue = DispatchQueue(label: "hortus.media.watch", qos: .utility)
    private var entries: [String: WatchEntry] = [:]

    private init() {}

    nonisolated static func canonicalPath(_ rawPath: String) -> String {
        URL(fileURLWithPath: rawPath).standardizedFileURL.path
    }

    func subscribe(
        path rawPath: String,
        mask: DispatchSource.FileSystemEvent,
        handler: @escaping @MainActor @Sendable () -> Void
    ) -> Subscription {
        let path = Self.canonicalPath(rawPath)
        let token = UUID()
        let maskRaw = mask.rawValue
        queue.async { [self] in
            let eventMask = DispatchSource.FileSystemEvent(rawValue: maskRaw)
            if var existing = entries[path] {
                existing.handlers[token] = handler
                if !existing.mask.isSuperset(of: eventMask) {
                    let mergedMask = existing.mask.union(eventMask)
                    existing.source?.cancel()
                    existing.source = makeSource(path: path, mask: mergedMask)
                    existing.mask = mergedMask
                }
                entries[path] = existing
                return
            }
            let source = makeSource(path: path, mask: eventMask)
            entries[path] = WatchEntry(source: source, mask: eventMask, handlers: [token: handler])
        }
        return Subscription(path: path, token: token)
    }

    func unsubscribe(_ subscriptions: [Subscription]) {
        guard !subscriptions.isEmpty else { return }
        queue.async { [self] in
            for sub in subscriptions {
                guard var existing = entries[sub.path] else { continue }
                existing.handlers.removeValue(forKey: sub.token)
                if existing.handlers.isEmpty {
                    existing.source?.cancel()
                    entries.removeValue(forKey: sub.path)
                } else {
                    entries[sub.path] = existing
                }
            }
        }
    }

    private func makeSource(path: String, mask: DispatchSource.FileSystemEvent) -> DispatchSourceFileSystemObject? {
        let fd = open(path, O_EVTONLY)
        guard fd >= 0 else { return nil }
        let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: mask, queue: queue)
        source.setEventHandler { [weak self] in
            guard let self, let current = self.entries[path] else { return }
            let callbacks = Array(current.handlers.values)
            guard !callbacks.isEmpty else { return }
            Task { @MainActor in
                for callback in callbacks {
                    callback()
                }
            }
        }
        source.setCancelHandler { close(fd) }
        source.resume()
        return source
    }

    #if DEBUG
    func activeWatchedPathsSnapshot() -> Set<String> {
        queue.sync { Set(entries.keys) }
    }

    func activeSourceCount(for rawPath: String) -> Int {
        let canonical = Self.canonicalPath(rawPath)
        return queue.sync {
            guard let entry = entries[canonical] else { return 0 }
            return entry.source != nil ? 1 : 0
        }
    }

    func activeSubscriberCount(for rawPath: String) -> Int {
        let canonical = Self.canonicalPath(rawPath)
        return queue.sync { entries[canonical]?.handlers.count ?? 0 }
    }
    #endif
}

@MainActor
final class TableCanvas: NSView {
    override var isFlipped: Bool { true }
    private(set) var columns: [Double] = []
    private var texts: [NSAttributedString] = []
    private var rawSources: [String] = []
    private var baseHeights: [CGFloat] = []
    private(set) var heights: [CGFloat] = []
    private var rowOffsets: [CGFloat] = [0]
    private var colOffsets: [CGFloat] = [0]
    private var fontSize: Double = 15
    private(set) var bodyFont: String?
    private(set) var codeFont: String?
    private var increasedContrast: Bool = false
    private var cellLinks: [[TableCellLink]] = []
    private var cellTags: [[TableCellTag]] = []
    private var interactiveCellIndices: [Int] = []
    private var cellLabels: [String] = []
    private var cellElementCache: [Int: TableCellAccessibilityElement] = [:]
    private var allCellElementsCache: [TableCellAccessibilityElement]?
    #if DEBUG
    private(set) var lastDrawnRowRange: Range<Int> = 0..<0
    private(set) var lastDrawnCellCount: Int = 0
    #endif
    private var layoutCache: [Int: (storage: NSTextStorage, layout: NSLayoutManager, container: NSTextContainer)] = [:]
    private(set) var activeEditingCell: TableCellCoord?
    private var activeRowMinHeight: CGFloat?
    var edit: (() -> Void)?
    var onSelectCell: ((Int, Int, CGPoint) -> Void)?
    var onDoubleClickCell: ((Int, Int, CGFloat) -> Void)?
    var onContextMenu: ((Int, Int) -> NSMenu?)?
    var onOpenLink: ((String, String?) -> Void)?
    var onShowTag: ((String) -> Void)?

    init(_ block: MediaBlock, size: Double, math: [[PreparedMathBlock]], knowledge: KnowledgeMarkupInfo? = nil,
         increasedContrast: Bool = false, bodyFont: String? = nil, codeFont: String? = nil) {
        super.init(frame: .zero)
        setAccessibilityElement(true); setAccessibilityRole(.table)
        update(block, size: size, math: math, knowledge: knowledge, increasedContrast: increasedContrast,
               bodyFont: bodyFont, codeFont: codeFont)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    func update(_ block: MediaBlock, size: Double, math: [[PreparedMathBlock]], knowledge: KnowledgeMarkupInfo? = nil,
                increasedContrast: Bool = false, bodyFont: String? = nil, codeFont: String? = nil) {
        self.columns = block.columns
        self.fontSize = size
        self.bodyFont = bodyFont
        self.codeFont = codeFont
        self.increasedContrast = increasedContrast
        layoutCache.removeAll(keepingCapacity: true)
        let styling = SourceStyling(); styling.installReading([], size: size, bodyFont: bodyFont, codeFont: codeFont)
        var resolvedLookup: [String: Bool] = [:]
        if let links = knowledge?.links {
            for link in links where !link.inDiagram && !link.attachment {
                let key = Self.linkLookupKey(target: link.target, heading: link.heading)
                resolvedLookup[key] = link.resolvedPath != nil
            }
        }
        var allLinks: [[TableCellLink]] = []
        var allTags: [[TableCellTag]] = []
        var cellLabels: [String] = []
        var sources: [String] = []
        let texts = block.cells.enumerated().map { index, cell -> NSAttributedString in
            sources.append(cell.source)
            let header: UInt32 = index < block.columns.count ? 2 : 0
            let parsedLinks = Self.extractWikilinks(from: cell.source)
            var linkCursor = 0
            var lastLinkEnd: Int?
            var currentParsed: (target: String, heading: String?)?
            var linksForCell: [TableCellLink] = []
            var tagsForCell: [TableCellTag] = []
            let text = NSMutableAttributedString(string: cell.text, attributes: styling.style(header))
            for run in cell.runs {
                let range = NSRange(location: Int(run.start), length: Int(run.length))
                guard NSMaxRange(range) <= text.length else { continue }
                var mask = SourceStyleMask(rawValue: run.mask | header)
                if SourceStyleMask(rawValue: run.mask).contains(.wiki) {
                    let parsed: (target: String, heading: String?)?
                    if let prevEnd = lastLinkEnd, prevEnd == range.location {
                        parsed = currentParsed
                    } else {
                        parsed = linkCursor < parsedLinks.count ? parsedLinks[linkCursor] : nil
                        linkCursor += 1
                        currentParsed = parsed
                    }
                    lastLinkEnd = NSMaxRange(range)
                    if let parsed {
                        let key = Self.linkLookupKey(target: parsed.target, heading: parsed.heading)
                        let resolved = resolvedLookup[key] ?? true
                        let broken = knowledge != nil && !resolved
                        if broken { mask.insert(.unresolved) }
                        linksForCell.append(TableCellLink(range: range, target: parsed.target,
                                                          heading: parsed.heading, broken: broken))
                    }
                } else {
                    lastLinkEnd = nil
                    currentParsed = nil
                    if SourceStyleMask(rawValue: run.mask).contains(.tag) {
                        let raw = (cell.text as NSString).substring(with: range)
                        let tag = raw.hasPrefix("#") ? String(raw.dropFirst()) : raw
                        if !tag.isEmpty {
                            tagsForCell.append(TableCellTag(range: range, tag: tag))
                        }
                    }
                }
                text.setAttributes(styling.style(mask.rawValue), range: range)
            }
            if index < math.count {
                for formula in math[index] {
                    let range = NSRange(location: Int(formula.block.displayStart), length: Int(formula.block.displayLength))
                    guard NSMaxRange(range) <= text.length else { continue }
                    let attachment = NSTextAttachment()
                    let color = styling.style(formula.block.mask | header)[.foregroundColor] as? NSColor ?? .textColor
                    attachment.attachmentCell = TableMathCell(formula, color: color)
                    text.addAttribute(.attachment, value: attachment, range: range)
                }
            }
            let paragraph = NSMutableParagraphStyle()
            paragraph.lineSpacing = 4
            let alignment = block.alignments[index % block.columns.count]
            paragraph.alignment = alignment == 1 ? .center : alignment == 2 ? .right : .left
            // 列宽已保证放得下最长的词；按词换行，超长网址系统会自己按字符断
            paragraph.lineBreakMode = .byWordWrapping
            text.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: text.length))
            allLinks.append(linksForCell)
            allTags.append(tagsForCell)
            cellLabels.append(Self.accessibleText(for: cell))
            return text
        }
        self.texts = texts
        self.rawSources = sources
        self.cellLinks = allLinks
        self.cellTags = allTags
        self.interactiveCellIndices = texts.indices.filter {
            !allLinks[$0].isEmpty || !allTags[$0].isEmpty
        }
        self.cellLabels = cellLabels
        self.cellElementCache.removeAll(keepingCapacity: true)
        self.allCellElementsCache = nil
        let minRowHeight = Self.minimumRowHeight(fontSize: size, bodyFont: bodyFont)
        self.baseHeights = (0..<Int(block.rows)).map { row in
            (0..<block.columns.count).map { column in
                let text = texts[row * block.columns.count + column]
                let measured = ceil(text.boundingRect(
                    with: CGSize(width: max(1, block.columns[column] - 20), height: .greatestFiniteMagnitude),
                    options: [.usesLineFragmentOrigin, .usesFontLeading]).height) + 16
                return max(minRowHeight, measured)
            }.max() ?? minRowHeight
        }
        recomputeHeightsAndFrame()
        setAccessibilityLabel(cellLabels.joined(separator: ", "))
        toolTip = math.flatMap { $0 }.compactMap(\.reason).joined(separator: "\n")
        setAccessibilityHelp(toolTip)
        needsDisplay = true
    }

    /// 统一单行与空行的最小行高，确保 `TableCanvas.update`、`applyOptimistic` 与格内编辑器测量同口径。
    static func minimumRowHeight(fontSize: Double, bodyFont: String? = nil) -> CGFloat {
        let font = AppFonts.bodyFont(family: bodyFont, size: fontSize)
        return ceil(font.ascender - font.descender + font.leading) + 16
    }

    func baseRowHeight(at row: Int) -> CGFloat {
        guard row >= 0, row < baseHeights.count else { return Self.minimumRowHeight(fontSize: fontSize, bodyFont: bodyFont) }
        return baseHeights[row]
    }

    func setActiveEditingCell(_ coord: TableCellCoord?, minimumRowHeight: CGFloat?) {
        activeEditingCell = coord
        activeRowMinHeight = minimumRowHeight
        recomputeHeightsAndFrame()
        needsDisplay = true
    }

    /// 内存级乐观更新：在后台 Rust 重新排版完成前的 0 ms 内立即响应单元格编辑与行列增删。
    func applyOptimistic(model: TableModel, activeCell: TableCellCoord?) {
        let oldCols = columns.count
        let oldRows = baseHeights.count
        let newCols = model.columnCount
        let newRows = model.rowCount
        guard newCols > 0, newRows > 0 else { return }

        let styling = SourceStyling(); styling.installReading([], size: fontSize, bodyFont: bodyFont, codeFont: codeFont)
        func styledPlain(_ source: String, row: Int, column: Int) -> NSAttributedString {
            let header: UInt32 = row == 0 ? 2 : 0
            let display = source.replacingOccurrences(of: "<br>", with: "\n")
                .replacingOccurrences(of: "\\|", with: "|")
            let attr = NSMutableAttributedString(string: display, attributes: styling.style(header))
            let paragraph = NSMutableParagraphStyle()
            paragraph.lineSpacing = 4
            paragraph.alignment = model.alignments[column].textAlignment
            paragraph.lineBreakMode = .byWordWrapping
            attr.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: attr.length))
            return attr
        }

        let defaultColWidth: Double = max(92, columns.last ?? 110)
        if oldCols != newCols {
            var nextCols = Array(columns.prefix(newCols))
            while nextCols.count < newCols { nextCols.append(defaultColWidth) }
            columns = nextCols
        }

        var nextTexts: [NSAttributedString] = []
        var nextSources: [String] = []
        nextTexts.reserveCapacity(newRows * newCols)
        nextSources.reserveCapacity(newRows * newCols)

        let canPreserveRich = (oldCols == newCols)
        for r in 0..<newRows {
            for c in 0..<newCols {
                let src = model.rows[r][c]
                nextSources.append(src)
                if canPreserveRich, r < oldRows {
                    let oldIdx = r * oldCols + c
                    if oldIdx < texts.count, oldIdx < rawSources.count, rawSources[oldIdx] == src {
                        let copy = NSMutableAttributedString(attributedString: texts[oldIdx])
                        let paragraph = NSMutableParagraphStyle()
                        paragraph.lineSpacing = 4
                        paragraph.alignment = model.alignments[c].textAlignment
                        paragraph.lineBreakMode = .byWordWrapping
                        copy.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: copy.length))
                        nextTexts.append(copy)
                        continue
                    }
                }
                nextTexts.append(styledPlain(src, row: r, column: c))
            }
        }

        texts = nextTexts
        rawSources = nextSources
        layoutCache.removeAll(keepingCapacity: true)
        let minRowHeight = Self.minimumRowHeight(fontSize: fontSize, bodyFont: bodyFont)
        baseHeights = (0..<newRows).map { row in
            (0..<newCols).map { column in
                let text = texts[row * newCols + column]
                let measured = ceil(text.boundingRect(
                    with: CGSize(width: max(1, columns[column] - 20), height: .greatestFiniteMagnitude),
                    options: [.usesLineFragmentOrigin, .usesFontLeading]).height) + 16
                return max(minRowHeight, measured)
            }.max() ?? minRowHeight
        }
        activeEditingCell = activeCell
        activeRowMinHeight = nil
        recomputeHeightsAndFrame()
        needsDisplay = true
    }

    private static func rebuildOffsets(for sizes: [CGFloat]) -> [CGFloat] {
        var offsets: [CGFloat] = []
        offsets.reserveCapacity(sizes.count + 1)
        var cursor: CGFloat = 0
        offsets.append(0)
        for size in sizes {
            cursor += size
            offsets.append(cursor)
        }
        return offsets
    }

    private static func index(containing value: CGFloat, in offsets: [CGFloat]) -> Int? {
        let count = offsets.count - 1
        guard count > 0, value >= offsets[0], value < offsets[count] else { return nil }
        var low = 0
        var high = count - 1
        while low <= high {
            let mid = low + (high - low) / 2
            if value < offsets[mid] {
                high = mid - 1
            } else if value >= offsets[mid + 1] {
                low = mid + 1
            } else {
                return mid
            }
        }
        return nil
    }

    private static func visibleIndexRange(minValue: CGFloat, maxValue: CGFloat, in offsets: [CGFloat]) -> Range<Int> {
        let count = offsets.count - 1
        guard count > 0, maxValue > minValue else { return 0..<0 }
        // 第一个满足 offsets[i + 1] > minValue 的索引
        var low = 0
        var high = count
        while low < high {
            let mid = low + (high - low) / 2
            if offsets[mid + 1] <= minValue {
                low = mid + 1
            } else {
                high = mid
            }
        }
        let first = low
        guard first < count, offsets[first] < maxValue else { return 0..<0 }
        // 第一个满足 offsets[i] >= maxValue 的索引
        low = first + 1
        high = count
        while low < high {
            let mid = low + (high - low) / 2
            if offsets[mid] < maxValue {
                low = mid + 1
            } else {
                high = mid
            }
        }
        return first..<low
    }

    private func cellElement(row: Int, column: Int) -> TableCellAccessibilityElement? {
        guard !columns.isEmpty, row >= 0, row < heights.count, column >= 0, column < columns.count else { return nil }
        let index = row * columns.count + column
        guard index < cellLabels.count else { return nil }
        if let existing = cellElementCache[index] { return existing }
        let element = TableCellAccessibilityElement(owner: self, row: row, column: column, label: cellLabels[index])
        cellElementCache[index] = element
        return element
    }

    private func recomputeHeightsAndFrame() {
        var computed = baseHeights
        if let active = activeEditingCell, let minH = activeRowMinHeight,
           active.row >= 0, active.row < computed.count {
            computed[active.row] = max(computed[active.row], minH)
        }
        heights = computed
        rowOffsets = Self.rebuildOffsets(for: computed)
        colOffsets = Self.rebuildOffsets(for: columns.map { CGFloat($0) })
        let totalWidth = colOffsets.last ?? 0
        let totalHeight = rowOffsets.last ?? 0
        if abs(frame.width - totalWidth) > 0.25 || abs(frame.height - totalHeight) > 0.25 {
            frame.size = CGSize(width: totalWidth, height: totalHeight)
        }
    }

    func cellCoordinate(at point: CGPoint) -> TableCellCoord? {
        guard let row = Self.index(containing: point.y, in: rowOffsets),
              let col = Self.index(containing: point.x, in: colOffsets) else { return nil }
        return TableCellCoord(row: row, column: col)
    }

    private static func accessibleText(for cell: TableCell) -> String {
        let label = NSMutableString(string: cell.text)
        for formula in cell.math.reversed() where !formula.latex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let range = NSRange(location: Int(formula.displayStart), length: Int(formula.displayLength))
            if NSMaxRange(range) <= label.length {
                label.replaceCharacters(in: range, with: L10n.string("Formula: %@", formula.latex))
            }
        }
        return label as String
    }

    private static func linkLookupKey(target: String, heading: String?) -> String {
        target.lowercased() + "\u{0}" + (heading?.lowercased() ?? "")
    }

    /// 按源码顺序提取单元格内的非嵌入双链目标与标题片段，与 Rust 生成的双链 run 一一对应。
    private static func extractWikilinks(from source: String) -> [(target: String, heading: String?)] {
        var result: [(target: String, heading: String?)] = []
        let chars = Array(source)
        var i = 0
        var inCode = false
        while i < chars.count {
            if chars[i] == "\\" && i + 1 < chars.count {
                i += 2; continue
            }
            if chars[i] == "`" {
                inCode.toggle(); i += 1; continue
            }
            if !inCode && i + 1 < chars.count && chars[i] == "[" && chars[i + 1] == "[" {
                let isEmbed = i > 0 && chars[i - 1] == "!"
                var j = i + 2
                while j + 1 < chars.count && !(chars[j] == "]" && chars[j + 1] == "]") { j += 1 }
                if j + 1 < chars.count {
                    if !isEmbed {
                        let inner = String(chars[(i + 2)..<j])
                        let rawBeforeAlias = inner.split(separator: "|", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? inner
                        let beforeAlias = rawBeforeAlias.hasSuffix("\\") ? String(rawBeforeAlias.dropLast()) : rawBeforeAlias
                        let parts = beforeAlias.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false)
                        let target = String(parts[0]).trimmingCharacters(in: .whitespaces)
                        let heading = parts.count > 1 ? String(parts[1]).trimmingCharacters(in: .whitespaces) : nil
                        if !target.isEmpty || (heading?.isEmpty == false) {
                            result.append((target, heading?.isEmpty == true ? nil : heading))
                        }
                    }
                    i = j + 2
                    continue
                }
            }
            i += 1
        }
        return result
    }

    #if DEBUG
    var inspectionCells: [[String: Any]] {
        texts.enumerated().map { index, text in
            var sizes: [Double] = [], bold: [Bool] = []
            text.enumerateAttribute(.font, in: NSRange(location: 0, length: text.length)) { value, _, _ in
                if let font = value as? NSFont {
                    sizes.append(font.pointSize)
                    bold.append(NSFontManager.shared.traits(of: font).contains(.boldFontMask))
                }
            }
            let links = index < cellLinks.count ? cellLinks[index].map {
                ["target": $0.target, "heading": $0.heading ?? "", "broken": $0.broken] as [String: Any]
            } : []
            return ["text": text.string, "font_sizes": sizes, "bold": bold, "links": links]
        }
    }
    #endif

    func cellFrame(row: Int, column: Int) -> NSRect {
        guard row >= 0, row + 1 < rowOffsets.count, column >= 0, column + 1 < colOffsets.count else { return .zero }
        let x = colOffsets[column]
        let y = rowOffsets[row]
        return NSRect(x: x, y: y, width: colOffsets[column + 1] - x, height: rowOffsets[row + 1] - y)
    }

    override func accessibilityChildren() -> [Any]? {
        if let cached = allCellElementsCache { return cached }
        guard !columns.isEmpty else { return [] }
        let elements = cellLabels.indices.compactMap { index -> TableCellAccessibilityElement? in
            cellElement(row: index / columns.count, column: index % columns.count)
        }
        allCellElementsCache = elements
        return elements
    }

    override func accessibilityHitTest(_ point: NSPoint) -> Any? {
        let hit = MainActor.assumeIsolated { () -> AccessibilityHitResult in
            if let formula = cachedFormulaAccessibility(at: point) {
                return AccessibilityHitResult(value: formula)
            }
            let local: NSPoint
            if let window {
                local = convert(window.convertPoint(fromScreen: point), from: nil)
            } else {
                local = point
            }
            if let coord = cellCoordinate(at: local),
               let element = cellElement(row: coord.row, column: coord.column) {
                return AccessibilityHitResult(value: element)
            }
            return AccessibilityHitResult(value: nil)
        }
        return hit.value ?? super.accessibilityHitTest(point)
    }

    override func draw(_ dirtyRect: NSRect) {
        // 8 pt 连续圆角外框 + 0.5 pt 细腻描边；按 dirtyRect 二分定位可见行列裁剪绘制，杜绝全表重绘。
        let isDark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let highContrast = MacTextUtilities.increasedContrast(for: self, override: increasedContrast)
        let cornerRadius = min(TableVisualStyle.cornerRadius, bounds.width * 0.5, bounds.height * 0.5)
        let clipPath = NSBezierPath(roundedRect: bounds, xRadius: cornerRadius, yRadius: cornerRadius)

        NSGraphicsContext.saveGraphicsState()
        clipPath.addClip()

        let visibleRows = Self.visibleIndexRange(minValue: dirtyRect.minY - 1, maxValue: dirtyRect.maxY + 1, in: rowOffsets)
        let visibleCols = Self.visibleIndexRange(minValue: dirtyRect.minX - 1, maxValue: dirtyRect.maxX + 1, in: colOffsets)
        #if DEBUG
        lastDrawnRowRange = visibleRows
        var drawnCells = 0
        #endif
        let bodyLines = NSBezierPath()
        bodyLines.lineWidth = TableVisualStyle.bodyDividerWidth
        let colCount = columns.count
        for row in visibleRows {
            let y = rowOffsets[row]
            let height = heights[row]
            let rowRect = CGRect(x: 0, y: y, width: bounds.width, height: height)
            if row == 0 {
                TableVisualStyle.headerFillColor(dark: isDark, increasedContrast: highContrast).setFill()
                rowRect.fill()
            } else if row % 2 == 0 {
                TableVisualStyle.evenRowFillColor(dark: isDark, increasedContrast: highContrast).setFill()
                rowRect.fill()
            }
            for column in visibleCols where activeEditingCell != TableCellCoord(row: row, column: column) {
                let index = row * colCount + column
                if index < texts.count {
                    let x = colOffsets[column]
                    let width = colOffsets[column + 1] - x
                    texts[index].draw(with: CGRect(x: x + 10, y: y + 8, width: width - 20, height: height - 8),
                        options: [.usesLineFragmentOrigin, .usesFontLeading])
                    #if DEBUG
                    drawnCells += 1
                    #endif
                }
            }
            let bottomY = rowOffsets[row + 1]
            if row == 0 && heights.count > 1 {
                TableVisualStyle.headerDividerColor(dark: isDark, increasedContrast: highContrast).setFill()
                CGRect(x: 0, y: bottomY - TableVisualStyle.headerDividerWidth, width: bounds.width, height: TableVisualStyle.headerDividerWidth).fill()
            } else if row < heights.count - 1 {
                bodyLines.move(to: CGPoint(x: 0, y: bottomY))
                bodyLines.line(to: CGPoint(x: bounds.width, y: bottomY))
            }
        }
        #if DEBUG
        lastDrawnCellCount = drawnCells
        #endif
        if !bodyLines.isEmpty {
            TableVisualStyle.bodyDividerColor(dark: isDark, increasedContrast: highContrast).setStroke()
            bodyLines.stroke()
        }

        // 高亮当前活动编辑格：克制的语义淡底 + 1.5 pt controlAccentColor 细框（随圆角外框柔和裁剪）。
        if let active = activeEditingCell {
            let rect = cellFrame(row: active.row, column: active.column)
            if !rect.isEmpty && rect.intersects(dirtyRect) {
                let inset = rect.insetBy(dx: 0.75, dy: 0.75)
                let path = NSBezierPath(roundedRect: inset, xRadius: 3, yRadius: 3)
                NSColor.controlAccentColor.withAlphaComponent(isDark ? 0.11 : 0.06).setFill()
                path.fill()
                NSColor.controlAccentColor.withAlphaComponent(highContrast ? 0.95 : (isDark ? 0.85 : 0.78)).setStroke()
                path.lineWidth = 1.5
                path.stroke()
            }
        }

        NSGraphicsContext.restoreGraphicsState()

        // 0.5 pt 连续圆角外边框
        let borderWidth = highContrast ? TableVisualStyle.increasedContrastOuterBorderWidth : TableVisualStyle.outerBorderWidth
        let borderInset = borderWidth * 0.5
        let borderRect = bounds.insetBy(dx: borderInset, dy: borderInset)
        let borderPath = NSBezierPath(
            roundedRect: borderRect,
            xRadius: max(0, cornerRadius - borderInset),
            yRadius: max(0, cornerRadius - borderInset)
        )
        borderPath.lineWidth = borderWidth
        TableVisualStyle.outerBorderColor(dark: isDark, increasedContrast: highContrast).setStroke()
        borderPath.stroke()
    }

    override func resetCursorRects() {
        super.resetCursorRects()
        guard onOpenLink != nil || onShowTag != nil, !columns.isEmpty else { return }
        let colCount = columns.count
        for cellIndex in interactiveCellIndices {
            let links = cellLinks[cellIndex]
            let tags = cellTags[cellIndex]
            guard let cached = layout(for: cellIndex) else { continue }
            let row = cellIndex / colCount
            let column = cellIndex % colCount
            guard row < rowOffsets.count, column < colOffsets.count else { continue }
            let originX = colOffsets[column] + 10
            let originY = rowOffsets[row] + 8
            for range in links.map(\.range) + tags.map(\.range) {
                let glyphs = cached.layout.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
                let rect = cached.layout.boundingRect(forGlyphRange: glyphs, in: cached.container)
                    .offsetBy(dx: originX, dy: originY)
                if !rect.isEmpty { addCursorRect(rect, cursor: .pointingHand) }
            }
        }
    }

    private func hitTestCell(at point: CGPoint) -> (cell: Int, character: Int)? {
        guard let row = Self.index(containing: point.y, in: rowOffsets),
              let col = Self.index(containing: point.x, in: colOffsets) else { return nil }
        let cell = row * columns.count + col
        guard let cached = layout(for: cell) else { return nil }
        let local = CGPoint(x: point.x - (colOffsets[col] + 10), y: point.y - (rowOffsets[row] + 8))
        guard local.x >= 0, local.y >= 0 else { return nil }
        var fraction: CGFloat = 0
        let index = cached.layout.characterIndex(for: local, in: cached.container,
                                                 fractionOfDistanceBetweenInsertionPoints: &fraction)
        guard index < texts[cell].length else { return nil }
        let glyphIndex = cached.layout.glyphIndexForCharacter(at: index)
        let rect = cached.layout.boundingRect(forGlyphRange: NSRange(location: glyphIndex, length: 1), in: cached.container)
        guard rect.insetBy(dx: -2, dy: -2).contains(local) else { return nil }
        return (cell, index)
    }

    private func enclosingDiagramTextView() -> DiagramTextView? {
        var ancestor = superview
        while let current = ancestor {
            if let host = current as? DiagramTextView { return host }
            ancestor = current.superview
        }
        return nil
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        if onOpenLink != nil || onShowTag != nil {
            if let (cell, index) = hitTestCell(at: point) {
                if let link = cellLinks[cell].first(where: { NSLocationInRange(index, $0.range) }),
                   let onOpenLink {
                    if event.clickCount == 1 {
                        onOpenLink(link.target, link.heading)
                    }
                    return
                }
                if let tag = cellTags[cell].first(where: { NSLocationInRange(index, $0.range) }),
                   let onShowTag {
                    if event.clickCount == 1 {
                        onShowTag(tag.tag)
                    }
                    return
                }
            }
        }
        if let onSelectCell, let coord = cellCoordinate(at: point) {
            onSelectCell(coord.row, coord.column, point)
            return
        }
        if DiagramTextView.isUnmodifiedDoubleClick(event),
           let onDoubleClickCell,
           let coord = cellCoordinate(at: point) {
            let rect = cellFrame(row: coord.row, column: coord.column)
            if let host = enclosingDiagramTextView(), !host.isEmbedded {
                let rectInHost = convert(rect, to: host)
                let offset = host.viewportOffsetForRect(rectInHost) ?? (rectInHost.minY - host.visibleRect.minY)
                onDoubleClickCell(coord.row, coord.column, offset)
            } else {
                onDoubleClickCell(coord.row, coord.column, 0)
            }
            return
        }
        edit?()
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        if let onContextMenu {
            let point = convert(event.locationInWindow, from: nil)
            let coord = cellCoordinate(at: point) ?? TableCellCoord(row: 0, column: 0)
            if let menu = onContextMenu(coord.row, coord.column) {
                return menu
            }
        }
        return super.menu(for: event)
    }

    private func layout(for cell: Int) -> (layout: NSLayoutManager, container: NSTextContainer)? {
        guard cell >= 0, cell < texts.count, !columns.isEmpty else { return nil }
        if let cached = layoutCache[cell] { return (cached.layout, cached.container) }
        let storage = NSTextStorage(attributedString: texts[cell])
        let layout = NSLayoutManager()
        let container = NSTextContainer(size: CGSize(width: max(1, columns[cell % columns.count] - 20), height: .greatestFiniteMagnitude))
        container.lineFragmentPadding = 0
        layout.addTextContainer(container); storage.addLayoutManager(layout)
        layoutCache[cell] = (storage, layout, container)
        return (layout, container)
    }

    func formulaFrame(row: Int, column: Int, formulaIndex: Int) -> NSRect? {
        let cell = row * columns.count + column
        guard cell >= 0, cell < texts.count, let cached = layout(for: cell) else {
            return nil
        }
        // 位置查询才创建单元格布局，文字存储须和布局一起持有。
        var attachments: [NSRange] = []
        texts[cell].enumerateAttribute(.attachment, in: NSRange(location: 0, length: texts[cell].length)) { value, range, _ in
            if value is NSTextAttachment { attachments.append(range) }
        }
        guard formulaIndex < attachments.count else { return nil }
        let glyphs = cached.layout.glyphRange(forCharacterRange: attachments[formulaIndex], actualCharacterRange: nil)
        let rect = cached.layout.boundingRect(forGlyphRange: glyphs, in: cached.container)
        let x = columns.prefix(column).reduce(0, +) + 10
        let y = heights.prefix(row).reduce(0, +) + 8
        return rect.offsetBy(dx: x, dy: y)
    }

    #if DEBUG
    var inspectionAttributedTexts: [NSAttributedString] { texts }
    var inspectionLinks: [[(range: NSRange, target: String, heading: String?, broken: Bool)]] {
        cellLinks.map { links in
            links.map { ($0.range, $0.target, $0.heading, $0.broken) }
        }
    }
    #endif
}

/// 表格的局部滚动和图片的快速查看均使用原生控件。
final class MediaView: NSView, @preconcurrency QLPreviewPanelDataSource {
    override var isFlipped: Bool { true }
    private(set) var prepared: PreparedMedia
    let vault: String
    private(set) var renderWidth: Double
    private(set) var renderSize: Double
    private(set) var renderBodyFont: String?
    private(set) var renderCodeFont: String?
    private(set) var knowledgeVersion: Int
    private(set) var renderDark: Bool
    private(set) var renderIncreasedContrast: Bool
    private(set) var renderScrollerStyle: NSScroller.Style
    private(set) var preferredSize: CGSize
    /// 最近一次已通知外层 TextKit 2 布局片段同步过的尺寸，避免先压制通知再对比时丢失高度变化。
    private(set) var lastNotifiedSize: CGSize
    var onEdit: (() -> Void)?
    var onSelectTableCell: ((Int, Int, CGPoint) -> Void)? {
        didSet { tableCanvas?.onSelectCell = onSelectTableCell }
    }
    var onDoubleClickTableCell: ((Int, Int, CGFloat) -> Void)? {
        didSet { tableCanvas?.onDoubleClickCell = onDoubleClickTableCell }
    }
    var onReadingDoubleClick: ((CGFloat?) -> Void)?
    var onTableContextMenu: ((Int, Int) -> NSMenu?)? {
        didSet { tableCanvas?.onContextMenu = onTableContextMenu }
    }
    var onOpenLink: ((String, String?) -> Void)? {
        didSet { tableCanvas?.onOpenLink = onOpenLink }
    }
    var onShowTag: ((String) -> Void)? {
        didSet { tableCanvas?.onShowTag = onShowTag }
    }
    var onSizeChange: (() -> Void)?
    private var embeddedCard: EmbeddedNoteView?
    var onRefresh: (() -> Void)? {
        didSet { syncWatchRegistration() }
    }
    var onImageDisplayed: (() -> Void)?
    private var image: CGImage?
    private var decoding: Task<Void, Never>?
    nonisolated(unsafe) private var watchSubscriptions: [MediaFileWatchHub.Subscription] = []
    private var previewItem: NSURL?
    private var decodeFailed = false
    private(set) var tableCanvas: TableCanvas?
    private var tableScroll: FormulaScrollView?
    var imagePending: Bool { decoding != nil }
    var hasDecodedImage: Bool { image != nil }

    override var isHidden: Bool {
        didSet {
            if isHidden {
                becameHidden()
            }
        }
    }

    init(_ prepared: PreparedMedia, width: Double, size: Double, vault: String,
         knowledge: KnowledgeMarkupInfo? = nil, knowledgeVersion: Int = 0,
         dark: Bool = false, increasedContrast: Bool = false,
         scrollerStyle: NSScroller.Style = NSScroller.preferredScrollerStyle,
         bodyFont: String? = nil, codeFont: String? = nil) {
        self.prepared = prepared; self.vault = vault
        self.renderWidth = width; self.renderSize = size
        self.renderBodyFont = bodyFont; self.renderCodeFont = codeFont
        self.knowledgeVersion = knowledgeVersion
        self.renderDark = dark; self.renderIncreasedContrast = increasedContrast
        self.renderScrollerStyle = scrollerStyle
        let block = prepared.block
        var table: TableCanvas?
        var tableScrolls = false
        var tableScrollbarHeight = 0.0
        if !block.columns.isEmpty {
            let canvas = TableCanvas(block, size: size, math: prepared.math, knowledge: knowledge,
                                     increasedContrast: increasedContrast, bodyFont: bodyFont, codeFont: codeFont); table = canvas
            tableScrolls = canvas.frame.width > width + 0.5
            tableScrollbarHeight = tableScrolls ? MathTypography.scrollbarHeight(style: scrollerStyle) : 0
            preferredSize = CGSize(width: min(width, canvas.frame.width), height: canvas.frame.height + tableScrollbarHeight + 12)
        } else if prepared.imageSize.width > 0 {
            let maximum = min(width, block.imageWidth.map(Double.init) ?? width)
            let scale = min(1, maximum / prepared.imageSize.width)
            preferredSize = CGSize(width: min(maximum, prepared.imageSize.width), height: prepared.imageSize.height * scale + 12)
        } else {
            let height: Double = prepared.reason.hasPrefix("embed.") ? 36 : prepared.reason == "image.remote" ? 84 : 64
            preferredSize = CGSize(width: width, height: height)
        }
        lastNotifiedSize = preferredSize
        super.init(frame: CGRect(origin: .zero, size: preferredSize))
        if prepared.reason.isEmpty, !block.imagePath.isEmpty { previewItem = NSURL(fileURLWithPath: block.imagePath) }
        if let table {
            tableCanvas = table
            table.edit = { [weak self] in self?.onEdit?() }
            if tableScrolls {
                let scroll = FormulaScrollView(frame: CGRect(origin: .zero, size: CGSize(width: preferredSize.width, height: table.frame.height + tableScrollbarHeight)))
                scroll.borderType = .noBorder
                scroll.drawsBackground = false
                scroll.contentView.drawsBackground = false
                scroll.scrollerStyle = scrollerStyle
                scroll.hasHorizontalScroller = true
                scroll.hasVerticalScroller = false
                scroll.verticalScrollElasticity = .none
                scroll.autohidesScrollers = true
                scroll.documentView = table
                tableScroll = scroll
                addSubview(scroll)
            } else {
                table.frame.origin = .zero
                addSubview(table)
            }
        } else {
            setAccessibilityElement(true)
            setAccessibilityRole(prepared.reason.hasPrefix("embed.") ? .staticText : .image)
            setAccessibilityLabel(prepared.reason.hasPrefix("embed.") ? L10n.string(prepared.reason, block.imageTarget) : block.imageAlt)
        }
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    deinit {
        if !watchSubscriptions.isEmpty {
            MediaFileWatchHub.shared.unsubscribe(watchSubscriptions)
        }
    }

    func canReuse(for next: PreparedMedia, width: Double, size: Double, vault: String,
                  knowledgeVersion: Int, dark: Bool = false, increasedContrast: Bool = false,
                  scrollerStyle: NSScroller.Style = NSScroller.preferredScrollerStyle,
                  bodyFont: String? = nil, codeFont: String? = nil) -> Bool {
        guard self.vault == vault, renderSize == size,
              renderBodyFont == bodyFont, renderCodeFont == codeFont else { return false }
        guard prepared.reason == next.reason, prepared.version == next.version,
              prepared.imageSize == next.imageSize else { return false }
        let a = prepared.block, b = next.block
        guard a.imagePath == b.imagePath, a.imageTarget == b.imageTarget, a.imageAlt == b.imageAlt,
              a.imageWidth == b.imageWidth, a.imageWiki == b.imageWiki,
              a.columns == b.columns, a.rows == b.rows else { return false }
        if !a.columns.isEmpty {
            guard abs(renderWidth - width) < 0.25,
                  self.knowledgeVersion == knowledgeVersion,
                  renderDark == dark,
                  renderIncreasedContrast == increasedContrast,
                  renderScrollerStyle == scrollerStyle,
                  a.cells == b.cells,
                  prepared.math.map({ $0.map(\.block.latex) }) == next.math.map({ $0.map(\.block.latex) }) else {
                return false
            }
            return true
        }
        if abs(renderWidth - width) < 0.25 { return true }
        // 宽度变化不影响未溢出的静态图片缩放尺寸时直接复用，避免重开关文件监听器。
        guard !a.imagePath.isEmpty, prepared.reason.isEmpty, prepared.imageSize.width > 0 else { return false }
        let explicitWidth = a.imageWidth ?? 0
        let targetWidth = explicitWidth > 0 ? Double(explicitWidth) : prepared.imageSize.width
        return targetWidth <= min(renderWidth, width)
    }

    /// 原地更新可视化表格：保留 `TableCanvas` 实例、既有 `activeRowMinHeight` 与已挂载格内编辑器，
    /// 避免后台刷新踢掉焦点、打断输入法或引起无意义的尺寸抖动。
    func updateTable(_ next: PreparedMedia, width: Double, size: Double,
                     knowledge: KnowledgeMarkupInfo? = nil, knowledgeVersion: Int = 0,
                     dark: Bool = false, increasedContrast: Bool = false,
                     scrollerStyle: NSScroller.Style = NSScroller.preferredScrollerStyle,
                     bodyFont: String? = nil, codeFont: String? = nil,
                     notifySizeChange: Bool = false) {
        guard let canvas = tableCanvas, !next.block.columns.isEmpty else { return }
        self.prepared = next
        self.renderWidth = width
        self.renderSize = size
        self.renderBodyFont = bodyFont
        self.renderCodeFont = codeFont
        self.knowledgeVersion = knowledgeVersion
        self.renderDark = dark
        self.renderIncreasedContrast = increasedContrast
        self.renderScrollerStyle = scrollerStyle
        canvas.update(next.block, size: size, math: next.math, knowledge: knowledge,
                      increasedContrast: increasedContrast, bodyFont: bodyFont, codeFont: codeFont)
        syncSizeFromTableCanvas(notifySizeChange: notifySizeChange)
    }

    func applyOptimisticTable(model: TableModel, activeCell: TableCellCoord?, notifySizeChange: Bool = true) {
        guard let canvas = tableCanvas else { return }
        canvas.applyOptimistic(model: model, activeCell: activeCell)
        syncSizeFromTableCanvas(notifySizeChange: notifySizeChange)
    }

    func markCurrentSizeNotified() {
        lastNotifiedSize = preferredSize
    }

    func syncSizeFromTableCanvas(notifySizeChange: Bool = true) {
        guard let canvas = tableCanvas else { return }
        let tableScrolls = canvas.frame.width > renderWidth + 0.5
        let scrollbarHeight = tableScrolls ? MathTypography.scrollbarHeight(style: renderScrollerStyle) : 0
        let nextSize = CGSize(width: min(renderWidth, canvas.frame.width), height: canvas.frame.height + scrollbarHeight + 12)
        let savedResponder = window?.firstResponder
        let responderInsideCanvas = (savedResponder as? NSView).map { $0 === canvas || $0.isDescendant(of: canvas) } ?? false
        let cellEditorResponder = responderInsideCanvas ? (savedResponder as? TableCellEditorTextView) : nil

        if tableScrolls {
            if let scroll = tableScroll {
                scroll.scrollerStyle = renderScrollerStyle
                scroll.frame = CGRect(origin: .zero, size: CGSize(width: nextSize.width, height: canvas.frame.height + scrollbarHeight))
            } else {
                let scroll = FormulaScrollView(frame: CGRect(origin: .zero, size: CGSize(width: nextSize.width, height: canvas.frame.height + scrollbarHeight)))
                scroll.borderType = .noBorder
                scroll.drawsBackground = false
                scroll.contentView.drawsBackground = false
                scroll.scrollerStyle = renderScrollerStyle
                scroll.hasHorizontalScroller = true
                scroll.hasVerticalScroller = false
                scroll.verticalScrollElasticity = .none
                scroll.autohidesScrollers = true
                let previousSuppress = cellEditorResponder?.suppressResignNotification ?? false
                cellEditorResponder?.suppressResignNotification = true
                canvas.removeFromSuperview()
                scroll.documentView = canvas
                tableScroll = scroll
                addSubview(scroll)
                if responderInsideCanvas, let responder = savedResponder {
                    window?.makeFirstResponder(responder)
                }
                cellEditorResponder?.suppressResignNotification = previousSuppress
            }
        } else if let scroll = tableScroll {
            let previousSuppress = cellEditorResponder?.suppressResignNotification ?? false
            cellEditorResponder?.suppressResignNotification = true
            scroll.documentView = nil
            scroll.removeFromSuperview()
            tableScroll = nil
            canvas.frame.origin = .zero
            addSubview(canvas)
            if responderInsideCanvas, let responder = savedResponder {
                window?.makeFirstResponder(responder)
            }
            cellEditorResponder?.suppressResignNotification = previousSuppress
        } else {
            canvas.frame.origin = .zero
        }

        let sizeChanged = abs(lastNotifiedSize.width - nextSize.width) > 0.5
            || abs(lastNotifiedSize.height - nextSize.height) > 0.5
        preferredSize = nextSize
        frame.size = nextSize
        if notifySizeChange && sizeChanged {
            lastNotifiedSize = nextSize
            onSizeChange?()
        }
    }

    func scrollTableCellToVisible(_ cellRectInCanvas: NSRect) {
        guard let scroll = tableScroll, let canvas = tableCanvas else { return }
        let target = cellRectInCanvas.insetBy(dx: -8, dy: 0).intersection(canvas.bounds)
        guard !target.isEmpty else { return }
        _ = scroll.contentView.scrollToVisible(target)
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    func existingEmbed(matching key: EmbedRequest.ReuseKey) -> EmbeddedNoteView? {
        guard let card = embeddedCard, card.request.reuseKey == key else { return nil }
        return card
    }

    func installEmbed(_ request: EmbedRequest, open: ((String, String?) -> Void)?, showTag: ((String) -> Void)?) {
        let card = existingEmbed(matching: request.reuseKey) ?? EmbeddedNoteView(request)
        card.onOpen = open
        card.onOpenLink = open
        card.onShowTag = showTag
        installEmbed(card)
    }

    func installEmbed(_ card: EmbeddedNoteView) {
        card.onDoubleClickCard = { [weak self] in
            guard let self else { return }
            self.onReadingDoubleClick?(self.measuredReadingViewportOffset())
        }
        if embeddedCard === card { return }
        embeddedCard?.tearDown()
        embeddedCard?.removeFromSuperview()
        embeddedCard = card
        card.onHeightChange = { [weak self] in self?.resizeEmbed() }
        addSubview(card)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel(card.cardAccessibilityLabel)
        resizeEmbed(force: true)
    }

    private func resizeEmbed(force: Bool = false) {
        guard let card = embeddedCard else { return }
        let height = max(36, card.preferredSize.height)
        guard force || abs(preferredSize.height - height) > 0.5 else { return }
        preferredSize = CGSize(width: preferredSize.width, height: height)
        lastNotifiedSize = preferredSize
        card.frame = CGRect(origin: .zero, size: preferredSize)
        frame.size = preferredSize
        onSizeChange?()
    }

    func detach() {
        decoding?.cancel(); decoding = nil
        image = nil
        embeddedCard?.tearDown()
        embeddedCard = nil
        clearWatches()
        onEdit = nil
        onSelectTableCell = nil
        onDoubleClickTableCell = nil
        onReadingDoubleClick = nil
        onTableContextMenu = nil
        onOpenLink = nil
        onShowTag = nil
        onSizeChange = nil
        onRefresh = nil
        onImageDisplayed = nil
        if QLPreviewPanel.sharedPreviewPanelExists(), let panel = QLPreviewPanel.shared(), panel.dataSource === self {
            panel.orderOut(nil); panel.dataSource = nil
        }
    }

    var hasMissingImageMedia: Bool {
        if prepared.reason == "image.missing" { return true }
        return embeddedCard?.hasMissingImageMedia == true
    }

    func reloadEmbeddedMediaIfNeeded() {
        guard let card = embeddedCard, card.hasMissingImageMedia else { return }
        card.reload()
    }

    #if DEBUG
    var inspectionEmbeddedCard: EmbeddedNoteView? { embeddedCard }
    var inspectionTableScrollView: FormulaScrollView? { tableScroll }
    var inspectionTableCellLinks: [[(range: NSRange, target: String, heading: String?, broken: Bool)]] {
        tableCanvas?.inspectionLinks ?? []
    }
    func simulateEmbedHeightGrowthForTesting(_ height: CGFloat) {
        guard let card = embeddedCard else { return }
        let nextHeight = max(36, height)
        guard abs(preferredSize.height - nextHeight) > 0.5 else { return }
        preferredSize = CGSize(width: preferredSize.width, height: nextHeight)
        lastNotifiedSize = preferredSize
        card.frame = CGRect(origin: .zero, size: preferredSize)
        frame.size = preferredSize
        onSizeChange?()
    }
    #endif

    var tableCanvasView: NSView? { tableCanvas }
    #if DEBUG
    var tableInspectionCells: [[String: Any]] { tableCanvas?.inspectionCells ?? [] }
    #endif
    func formulaFrame(row: Int, column: Int, formulaIndex: Int) -> NSRect? {
        tableCanvas?.formulaFrame(row: row, column: column, formulaIndex: formulaIndex)
    }
    func becameVisible() {
        guard prepared.block.columns.isEmpty else { return }
        guard image == nil, decoding == nil, prepared.reason.isEmpty, !decodeFailed else { return }
        let path = prepared.block.imagePath, vault = vault
        decoding = Task { [weak self] in
            let decoded = await LocalImageCache.shared.decode(path, vault: vault)
            guard let self, !Task.isCancelled else { return }
            decoding = nil
            guard !self.isHidden else { return }
            image = decoded; decodeFailed = decoded == nil; needsDisplay = true
            displayIfNeeded()
            onImageDisplayed?()
        }
    }

    /// 离屏隐藏后释放视图对 `CGImage` 的强引用（像素仍交由 `LocalImageCache` 真 LRU 管控，回滚可见时瞬时复用）。
    func becameHidden() {
        guard prepared.block.columns.isEmpty, embeddedCard == nil else { return }
        decoding?.cancel()
        decoding = nil
        if image != nil {
            image = nil
        }
    }

    private func clearWatches() {
        guard !watchSubscriptions.isEmpty else { return }
        let subs = watchSubscriptions
        watchSubscriptions = []
        MediaFileWatchHub.shared.unsubscribe(subs)
    }

    private func syncWatchRegistration() {
        // 空 refresh 回调（如 Agent 静态消息卡片或无刷新宿主）绝不注册文件/目录监听器。
        guard onRefresh != nil else {
            clearWatches()
            return
        }
        guard watchSubscriptions.isEmpty else { return }
        if !prepared.block.imagePath.isEmpty {
            watch()
        } else if prepared.reason == "image.missing" {
            watchVaultForMissingImage()
        }
    }

    private func watch() {
        let imagePath = prepared.block.imagePath
        let parentDir = URL(fileURLWithPath: imagePath).deletingLastPathComponent().path
        let vaultPath = vault
        let expectedVersion = prepared.version
        let mask: DispatchSource.FileSystemEvent = [.write, .delete, .rename, .attrib, .extend]
        var seen = Set<String>()
        for rawPath in [imagePath, parentDir] {
            let canonical = MediaFileWatchHub.canonicalPath(rawPath)
            guard seen.insert(canonical).inserted else { continue }
            let sub = MediaFileWatchHub.shared.subscribe(path: canonical, mask: mask) { [weak self] in
                guard let self, self.onRefresh != nil else { return }
                Task { [weak self] in
                    guard let self else { return }
                    let current = await LocalImageCache.shared.version(imagePath, vault: vaultPath)
                    if current != expectedVersion { self.onRefresh?() }
                }
            }
            watchSubscriptions.append(sub)
        }
    }

    /// 缺失图片尚未在库中解析出实体路径时，通过共享中心监听库根与常见附件目录，新增图片后自动清缓存并刷新。
    private func watchVaultForMissingImage() {
        guard !vault.isEmpty else { return }
        var directories = [vault]
        let attachments = URL(fileURLWithPath: vault).appendingPathComponent("attachments").path
        if FileManager.default.fileExists(atPath: attachments) { directories.append(attachments) }
        let mask: DispatchSource.FileSystemEvent = [.write, .rename, .extend]
        var seen = Set<String>()
        for rawPath in directories {
            let canonical = MediaFileWatchHub.canonicalPath(rawPath)
            guard seen.insert(canonical).inserted else { continue }
            let sub = MediaFileWatchHub.shared.subscribe(path: canonical, mask: mask) { [weak self] in
                guard let self, self.onRefresh != nil else { return }
                Task { [weak self] in
                    await LocalImageCache.shared.invalidateFailed()
                    self?.onRefresh?()
                }
            }
            watchSubscriptions.append(sub)
        }
    }
    override func draw(_ dirtyRect: NSRect) {
        guard prepared.block.columns.isEmpty, embeddedCard == nil else { return }
        if let image, let context = NSGraphicsContext.current?.cgContext {
            context.saveGState()
            context.translateBy(x: 0, y: preferredSize.height - 12); context.scaleBy(x: 1, y: -1)
            context.draw(image, in: CGRect(x: 0, y: 0, width: preferredSize.width, height: preferredSize.height - 12))
            context.restoreGState()
        } else {
            let block = prepared.block
            let reason = decodeFailed ? (block.imagePath.lowercased().hasSuffix(".svg") ? "image.svg_unsupported" : "image.decode_failed") : prepared.reason
            if reason.hasPrefix("embed.") {
                (L10n.string(reason, block.imageTarget) as NSString).draw(
                    with: CGRect(x: 0, y: 4, width: bounds.width, height: 20),
                    options: [.truncatesLastVisibleLine, .usesLineFragmentOrigin],
                    attributes: [.font: NSFont.systemFont(ofSize: 13), .foregroundColor: NSColor.secondaryLabelColor])
                return
            }
            let text = block.imageAlt.isEmpty ? block.imageTarget : block.imageAlt
            let title = NSAttributedString(string: text, attributes: [.font: NSFont.systemFont(ofSize: 14), .foregroundColor: NSColor.labelColor])
            title.draw(with: CGRect(x: 0, y: 4, width: bounds.width, height: 20), options: [.truncatesLastVisibleLine, .usesLineFragmentOrigin])
            if reason == "image.remote" {
                let link = NSAttributedString(string: block.imageTarget, attributes: [.font: NSFont.systemFont(ofSize: 12), .foregroundColor: NSColor.linkColor, .underlineStyle: NSUnderlineStyle.single.rawValue])
                link.draw(with: CGRect(x: 0, y: 27, width: bounds.width, height: 20), options: [.truncatesLastVisibleLine, .usesLineFragmentOrigin])
            }
            if !reason.isEmpty {
                (L10n.string(reason) as NSString).draw(at: CGPoint(x: 0, y: reason == "image.remote" ? 51 : 28), withAttributes: [.font: NSFont.systemFont(ofSize: 12), .foregroundColor: NSColor.secondaryLabelColor])
            }
        }
    }
    var isPreviewableLocalImage: Bool {
        prepared.block.columns.isEmpty && embeddedCard == nil && prepared.reason.isEmpty && !prepared.block.imagePath.isEmpty
    }

    func measuredReadingViewportOffset() -> CGFloat? {
        guard let host = superview as? DiagramTextView, !host.isEmbedded else { return nil }
        return host.viewportOffsetForRect(frame)
    }

    #if DEBUG
    var inspectionPreviewCount = 0
    var suppressPreviewPanelForTesting = false
    #endif

    override func mouseDown(with event: NSEvent) {
        if embeddedCard != nil {
            if DiagramTextView.isUnmodifiedDoubleClick(event), let onReadingDoubleClick {
                onReadingDoubleClick(measuredReadingViewportOffset())
            }
            return
        }
        if let onEdit { onEdit(); return }
        if prepared.reason == "image.remote" {
            let point = convert(event.locationInWindow, from: nil)
            let linkRect = CGRect(x: 0, y: 24, width: bounds.width, height: 24)
            if event.clickCount == 1,
               event.modifierFlags.intersection([.shift, .command, .option, .control]).isEmpty,
               let url = URL(string: prepared.block.imageTarget),
               ["http", "https"].contains(url.scheme?.lowercased() ?? "") {
                NSWorkspace.shared.open(url)
                return
            }
            if DiagramTextView.isUnmodifiedDoubleClick(event), !linkRect.contains(point),
               let onReadingDoubleClick {
                onReadingDoubleClick(measuredReadingViewportOffset())
            }
            return
        }
        // 本地图片：⌘+单击调用 QuickLook，无修饰键双击切入编辑态，普通单击不弹 QuickLook。
        if event.clickCount == 1, event.modifierFlags.contains(.command), isPreviewableLocalImage {
            showPreview()
            return
        }
        if DiagramTextView.isUnmodifiedDoubleClick(event), let onReadingDoubleClick {
            onReadingDoubleClick(measuredReadingViewportOffset())
        }
    }
    override func menu(for event: NSEvent) -> NSMenu? {
        if isPreviewableLocalImage {
            let menu = NSMenu()
            let item = NSMenuItem(
                title: L10n.string("Quick Look"),
                action: #selector(quickLookFromMenu(_:)),
                keyEquivalent: ""
            )
            item.target = self
            menu.addItem(item)
            return menu
        }
        return super.menu(for: event)
    }
    @objc private func quickLookFromMenu(_ sender: Any?) {
        showPreview()
    }
    func showPreview() {
        guard isPreviewableLocalImage else { return }
        #if DEBUG
        inspectionPreviewCount += 1
        if suppressPreviewPanelForTesting { return }
        #endif
        guard let panel = QLPreviewPanel.shared() else { return }
        panel.dataSource = self; panel.reloadData(); panel.makeKeyAndOrderFront(nil)
    }
    func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int { previewItem == nil ? 0 : 1 }
    func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! { previewItem }
}

struct NoteMedia {
    var range: NSRange
    let prepared: PreparedMedia
}

extension DiagramTextView {
    #if DEBUG
    var inspectionEmbeddedCards: [EmbeddedNoteView] { mediaViews.compactMap(\.inspectionEmbeddedCard) }
    #endif

    func installMedia(_ next: [NoteMedia], width: Double, size: Double, vault: String,
                      knowledge: KnowledgeMarkupInfo? = nil, knowledgeVersion: Int = 0,
                      bodyFont: String? = nil, codeFont: String? = nil,
                      onOpenLink: ((String, String?) -> Void)? = nil,
                      onShowTag: ((String) -> Void)? = nil,
                      refresh: (() -> Void)? = nil,
                      prepare: ((NoteMedia, MediaView) -> Void)? = nil) {
        guard !next.isEmpty || !mediaBlocks.isEmpty else { return }
        let oldMediaCount = mediaViews.count
        let oldSizes = mediaViews.map(\.lastNotifiedSize)
        let oldSizeByView = Dictionary(uniqueKeysWithValues: mediaViews.map { (ObjectIdentifier($0), $0.lastNotifiedSize) })
        let oldProjection = mediaProjection
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let contrast = increasedContrast
        let scrollerStyle = formulaScrollerStyle
        let activeTableView = !isReading ? tableEditor.activeMediaView : nil
        let activeTableRange = !isReading ? tableEditor.activeProjectedRange : nil
        let activeItemIndex: Int? = {
            guard activeTableView != nil else { return nil }
            let tableIndices = next.indices.filter { !next[$0].prepared.block.columns.isEmpty }
            guard !tableIndices.isEmpty else { return nil }
            if let activeTableRange {
                if let exact = tableIndices.first(where: { next[$0].range == activeTableRange }) {
                    return exact
                }
                if let overlap = tableIndices.first(where: { NSIntersectionRange(next[$0].range, activeTableRange).length > 0 }) {
                    return overlap
                }
            }
            return nil
        }()

        // 字典/队列 O(1) 配对复用池，替代 O(M²) `firstIndex + remove(at:)`。
        struct MediaReuseBucketKey: Hashable {
            let imagePath: String
            let imageTarget: String
            let reason: String
            let version: String
            let isTable: Bool
            let blockId: UInt64
        }
        var activeTablePool: MediaView?
        var exactBuckets: [MediaReuseBucketKey: [MediaView]] = [:]
        var tableBuckets: [UInt64: [MediaView]] = [:]
        var consumedIDs = Set<ObjectIdentifier>()
        for existing in mediaViews {
            if existing === activeTableView {
                activeTablePool = existing
                continue
            }
            let b = existing.prepared.block
            let key = MediaReuseBucketKey(
                imagePath: b.imagePath,
                imageTarget: b.imageTarget,
                reason: existing.prepared.reason,
                version: existing.prepared.version,
                isTable: !b.columns.isEmpty,
                blockId: b.columns.isEmpty ? 0 : b.blockId
            )
            exactBuckets[key, default: []].append(existing)
            if existing.tableCanvas != nil {
                tableBuckets[b.blockId, default: []].append(existing)
            }
        }

        func takeExactReusable(for prepared: PreparedMedia) -> MediaView? {
            let b = prepared.block
            let key = MediaReuseBucketKey(
                imagePath: b.imagePath,
                imageTarget: b.imageTarget,
                reason: prepared.reason,
                version: prepared.version,
                isTable: !b.columns.isEmpty,
                blockId: b.columns.isEmpty ? 0 : b.blockId
            )
            guard var bucket = exactBuckets[key], !bucket.isEmpty else { return nil }
            for idx in bucket.indices {
                let candidate = bucket[idx]
                let id = ObjectIdentifier(candidate)
                if consumedIDs.contains(id) { continue }
                if candidate.canReuse(
                    for: prepared, width: width, size: size, vault: vault,
                    knowledgeVersion: knowledgeVersion, dark: dark, increasedContrast: contrast,
                    scrollerStyle: scrollerStyle, bodyFont: bodyFont, codeFont: codeFont
                ) {
                    bucket.remove(at: idx)
                    exactBuckets[key] = bucket
                    consumedIDs.insert(id)
                    return candidate
                }
            }
            return nil
        }

        func takeTableReusable(blockId: UInt64) -> MediaView? {
            guard var bucket = tableBuckets[blockId], !bucket.isEmpty else { return nil }
            for idx in bucket.indices {
                let candidate = bucket[idx]
                let id = ObjectIdentifier(candidate)
                if consumedIDs.contains(id) { continue }
                if candidate.vault == vault && candidate.renderSize == size
                    && candidate.renderBodyFont == bodyFont && candidate.renderCodeFont == codeFont {
                    bucket.remove(at: idx)
                    tableBuckets[blockId] = bucket
                    consumedIDs.insert(id)
                    return candidate
                }
            }
            return nil
        }

        var syncedActiveTable: (range: NSRange, media: MediaView)?
        mediaPaintedAt = 0
        let previousViews = mediaViews
        mediaBlocks = next
        mediaViews = next.enumerated().map { itemIndex, item in
            let media: MediaView
            if itemIndex == activeItemIndex, let active = activeTablePool {
                activeTablePool = nil
                consumedIDs.insert(ObjectIdentifier(active))
                media = active
                media.updateTable(item.prepared, width: width, size: size,
                                  knowledge: knowledge, knowledgeVersion: knowledgeVersion,
                                  dark: dark, increasedContrast: contrast, scrollerStyle: scrollerStyle,
                                  bodyFont: bodyFont, codeFont: codeFont)
                syncedActiveTable = (item.range, media)
            } else if let reused = takeExactReusable(for: item.prepared) {
                media = reused
            } else if !item.prepared.block.columns.isEmpty,
                      let reusedTable = takeTableReusable(blockId: item.prepared.block.blockId) {
                media = reusedTable
                media.updateTable(item.prepared, width: width, size: size,
                                  knowledge: knowledge, knowledgeVersion: knowledgeVersion,
                                  dark: dark, increasedContrast: contrast, scrollerStyle: scrollerStyle,
                                  bodyFont: bodyFont, codeFont: codeFont)
            } else {
                media = MediaView(item.prepared, width: width, size: size, vault: vault,
                                  knowledge: knowledge, knowledgeVersion: knowledgeVersion,
                                  dark: dark, increasedContrast: contrast, scrollerStyle: scrollerStyle,
                                  bodyFont: bodyFont, codeFont: codeFont)
                media.isHidden = true
                addSubview(media)
            }
            media.onRefresh = refresh
            media.onOpenLink = isReading ? onOpenLink : nil
            media.onShowTag = isReading ? onShowTag : nil
            media.onSizeChange = { [weak self, weak media] in self?.invalidateMediaLayout(for: media) }
            media.onImageDisplayed = { [weak self] in self?.recordMediaDisplay() }
            prepare?(item, media)
            if !isReading {
                media.onDoubleClickTableCell = nil
                media.onReadingDoubleClick = nil
                if !item.prepared.block.columns.isEmpty {
                    media.onEdit = nil
                    media.onSelectTableCell = { [weak self, weak media] row, column, point in
                        guard let self, let media else { return }
                        self.tableEditor.beginEditing(mediaView: media, row: row, column: column, clickPointInCanvas: point)
                    }
                    media.onTableContextMenu = { [weak self, weak media] row, column in
                        guard let self, let media else { return nil }
                        return self.tableEditor.makeContextMenu(for: media, row: row, column: column)
                    }
                } else {
                    media.onSelectTableCell = nil
                    media.onTableContextMenu = nil
                    media.onEdit = { [weak self, weak media] in
                        guard let self, let media, !compositionActive,
                              let index = mediaViews.firstIndex(where: { $0 === media }) else { return }
                        window?.makeFirstResponder(self)
                        setSelectedRange(NSRange(location: mediaBlocks[index].range.location, length: 0))
                        editingCoordinator?.mediaSelectionChanged()
                    }
                }
            } else {
                media.onEdit = nil
                media.onSelectTableCell = nil
                media.onTableContextMenu = nil
                if isEmbedded {
                    media.onDoubleClickTableCell = { [weak self] _, _, _ in
                        self?.onEmbeddedDoubleClick?()
                    }
                    media.onReadingDoubleClick = { [weak self] _ in
                        self?.onEmbeddedDoubleClick?()
                    }
                } else if !item.prepared.block.columns.isEmpty {
                    media.onReadingDoubleClick = nil
                    media.onDoubleClickTableCell = { [weak self, weak media] row, column, viewportOffset in
                        guard let self, let media else { return }
                        _ = self.readingCoordinator?.handleTableDoubleClick(
                            media: media,
                            row: row,
                            column: column,
                            viewportOffset: viewportOffset
                        )
                    }
                } else {
                    media.onDoubleClickTableCell = nil
                    media.onReadingDoubleClick = { [weak self, weak media] viewportOffset in
                        guard let self, let media else { return }
                        _ = self.readingCoordinator?.handleMediaDoubleClick(
                            media: media,
                            viewportOffset: viewportOffset
                        )
                    }
                }
            }
            return media
        }
        if let syncedActiveTable {
            tableEditor.syncAfterMediaInstall(mediaRange: syncedActiveTable.range, mediaView: syncedActiveTable.media)
        } else if activeTableView != nil {
            tableEditor.endSession(commit: false, moveCaretTo: nil, restoreFocus: false)
        }
        let leftover = previousViews.filter { !consumedIDs.contains(ObjectIdentifier($0)) }
        let viewsChanged = mediaViews.count != oldMediaCount
            || mediaViews.contains { oldSizeByView[ObjectIdentifier($0)] == nil }
            || !leftover.isEmpty
        leftover.forEach { $0.detach(); $0.removeFromSuperview() }
        updateMediaProjection()
        var sizeInvalidated = false
        if oldProjection == mediaProjection {
            if mediaViews.count != oldMediaCount {
                invalidateMediaLayout()
                sizeInvalidated = true
            } else {
                for (index, media) in mediaViews.enumerated() {
                    let prev = oldSizeByView[ObjectIdentifier(media)] ?? oldSizes[index]
                    if abs(prev.width - media.preferredSize.width) > 0.5
                        || abs(prev.height - media.preferredSize.height) > 0.5 {
                        media.markCurrentSizeNotified()
                        invalidateMediaLayout(for: media)
                        sizeInvalidated = true
                    }
                }
            }
        }
        if viewsChanged || oldProjection != mediaProjection || sizeInvalidated {
            needsLayout = true
        }
        needsDisplay = true
    }
    func recordMediaDisplay() {
        guard mediaPaintedAt == 0, mediaViews.contains(where: { !$0.isHidden }),
              !mediaViews.contains(where: { !$0.isHidden && $0.imagePending }) else { return }
        mediaPaintedAt = ProcessInfo.processInfo.systemUptime
    }
    func updateMediaProjection() {
        let selections = selectedRanges.map(\.rangeValue)
        let activeTableRange = !isReading ? tableEditor.activeProjectedRange : nil
        let pendingTableRange = !isReading ? editingCoordinator?.pendingTableEntryRange : nil
        let projected = mediaBlocks.filter { item in
            if isReading { return true }
            if let activeTableRange,
               activeTableRange == item.range || NSIntersectionRange(activeTableRange, item.range).length > 0 {
                return true
            }
            if let pendingTableRange, !item.prepared.block.columns.isEmpty,
               pendingTableRange == item.range || NSIntersectionRange(pendingTableRange, item.range).length > 0 {
                return true
            }
            return !selections.contains { selection in
                selection.length == 0 ? NSLocationInRange(selection.location, item.range) : NSIntersectionRange(selection, item.range).length > 0
            }
        }.map(\.range)
        guard projected != mediaProjection else { return }
        mediaProjection = projected
        updateProjectionRanges()
        invalidateMediaLayout()
    }
    var projectedMathParagraphs: [NSRange] {
        isReading ? [] : editingMathBlocks.filter { !expandedMath.contains($0.item.identity) }.map(\.paragraphRange)
    }
    var collapsedProjectionRanges: [NSRange] {
        isReading ? [] : blocks.filter { $0.prepared != nil && !expanded.contains($0.ordinal) }.map(\.range)
            + projectedMediaParagraphs
            + projectedMathParagraphs
            + collapsedTypography.flatMap(\.hidden)
    }
    func updateProjectionRanges() {
        diagramStorage?.diagrams = collapsedProjectionRanges
        diagramStorage?.inlineMedia = isReading ? [] : mediaProjection.filter { !mediaReplacesParagraph($0) }
    }
    private func paragraphRange(_ range: NSRange) -> NSRange {
        guard let text: NSString = textStorage?.mutableString, NSMaxRange(range) <= text.length else { return range }
        return text.paragraphRange(for: range)
    }
    func mediaReplacesParagraph(_ range: NSRange) -> Bool {
        guard !isReading, let text: NSString = textStorage?.mutableString else { return true }
        guard range.location <= text.length, range.length <= text.length - range.location else { return false }
        let paragraph = paragraphRange(range)
        let before = NSRange(location: paragraph.location, length: range.location - paragraph.location)
        let after = NSRange(location: NSMaxRange(range), length: NSMaxRange(paragraph) - NSMaxRange(range))
        return text.substring(with: before).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && text.substring(with: after).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
    var projectedMediaParagraphs: [NSRange] {
        isReading ? [] : mediaProjection.filter { mediaReplacesParagraph($0) }.map { paragraphRange($0) }
    }
    func mediaIndices(at offset: Int) -> [Int] {
        mediaBlocks.indices.filter {
            mediaProjection.contains(mediaBlocks[$0].range)
                && (isReading ? mediaBlocks[$0].range.location : paragraphRange(mediaBlocks[$0].range).location) == offset
        }
    }
    func invalidateMediaLayout(for media: MediaView? = nil) {
        guard let content = textLayoutManager?.textContentManager else { return }
        media?.markCurrentSizeNotified()
        let readingAnchor = (media != nil && isReading && !isEmbedded) ? readingCoordinator?.visibleAnchor() : nil
        let targetRange: NSRange? = media.flatMap { target in
            mediaViews.firstIndex(where: { $0 === target }).flatMap { index in
                index < mediaBlocks.count ? mediaBlocks[index].range : nil
            }
        }
        let editingAnchor: (location: Int, offset: CGFloat)?
        if let media, !isReading, !isEmbedded, tableEditor.activeMediaView !== media {
            let excluded: [NSRange]
            if let targetRange, let storage = textStorage,
               targetRange.location >= 0, NSMaxRange(targetRange) <= storage.length {
                excluded = [paragraphRange(targetRange)]
            } else {
                excluded = targetRange.map { [$0] } ?? []
            }
            editingAnchor = editingCoordinator?.captureMediaLayoutAnchor(excluding: excluded)
        } else {
            editingAnchor = nil
        }
        if let targetRange, let storage = textStorage,
           targetRange.location >= 0, NSMaxRange(targetRange) <= storage.length {
            let paraRange = paragraphRange(targetRange)
            if paraRange.length > 0, NSMaxRange(paraRange) <= storage.length,
               let startLocation = content.location(content.documentRange.location, offsetBy: paraRange.location),
               let endLocation = content.location(content.documentRange.location, offsetBy: NSMaxRange(paraRange)),
               let invalidRange = NSTextRange(location: startLocation, end: endLocation) {
                // 仅使当前受影响的单个媒体段落失效，让 TextKit 2 增量平移后续片段，避免波及下文导致高度塌缩。
                content.performEditingTransaction {
                    storage.edited(.editedAttributes, range: paraRange, changeInLength: 0)
                }
                textLayoutManager?.invalidateLayout(for: invalidRange)
            }
        } else {
            if let storage = textStorage, storage.length > 0 {
                content.performEditingTransaction { storage.edited(.editedAttributes, range: NSRange(location: 0, length: storage.length), changeInLength: 0) }
            }
            textLayoutManager?.invalidateLayout(for: content.documentRange)
        }
        needsLayout = true; needsDisplay = true
        if let readingAnchor {
            layoutSubtreeIfNeeded()
            readingCoordinator?.restore(readingAnchor)
        } else if let editingAnchor {
            layoutSubtreeIfNeeded()
            editingCoordinator?.restoreMediaLayoutAnchor(editingAnchor)
        }
    }
}
