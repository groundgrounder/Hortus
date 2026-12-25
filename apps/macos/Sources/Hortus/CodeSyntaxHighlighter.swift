import AppKit

/// 零外部依赖多语言词法高亮语言类别（与 Linux 端 `code_syntax.rs` 对齐）。
enum CodeLanguage: Equatable, Hashable, Sendable {
    case rust
    case python
    case jsTs
    case c
    case cpp
    case go
    case java
    case swift
    case shell
    case json
    case toml
    case yaml
    case sql
    case html
    case css
    case generic

    nonisolated static func from(label: String?) -> CodeLanguage {
        guard let raw = label else { return .generic }
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "rs", "rust": return .rust
        case "py", "python", "py3", "python3": return .python
        case "js", "javascript", "mjs", "cjs", "ts", "typescript", "jsx", "tsx": return .jsTs
        case "c", "h": return .c
        case "cpp", "cc", "cxx", "hpp", "hh", "c++": return .cpp
        case "go", "golang": return .go
        case "java", "kt", "kotlin": return .java
        case "swift": return .swift
        case "sh", "bash", "zsh", "shell", "fish", "console": return .shell
        case "json", "jsonc", "json5": return .json
        case "toml": return .toml
        case "yaml", "yml": return .yaml
        case "sql", "sqlite", "postgres", "postgresql", "mysql": return .sql
        case "html", "htm", "xml", "svg": return .html
        case "css", "scss", "less": return .css
        default: return .generic
        }
    }
}

/// 词法高亮语义分类（7 类，与 Linux 端对齐）。
enum CodeSyntaxKind: Equatable, Hashable, Sendable, CaseIterable {
    case keyword
    case string
    case comment
    case number
    case type
    case function
    case attribute
}

/// 基于 UTF-16 单元偏移的词法高亮区间，直接对应 `NSAttributedString` / `NSTextStorage`。
struct CodeSyntaxSpan: Equatable, Hashable, Sendable {
    let range: NSRange
    let kind: CodeSyntaxKind
}

/// 统一描述阅读态与编辑态的代码块范围与围栏元数据。
struct CodeBlockDescriptor: Equatable, Hashable, Sendable {
    var range: NSRange
    var openingLine: NSRange
    var closingLine: NSRange
    var bodyRange: NSRange
    var language: String?
    var fenceChar: UTF16.CodeUnit
    var fenceCount: Int
    var isFenced: Bool
    var isTopLevel: Bool
    var isEmptyPlaceholder: Bool = false
}

/// macOS 现代技术文档低饱和词法高亮与代码卡片配色（与 Mermaid `theme.rs` OKLCH 6 色协调，自适应浅/深/增强对比度三态）。
enum CodeSyntaxPalette {
    /// 自适应浅/深/增强对比度的动态代码正文前景色。
    nonisolated static let dynamicBaseTextColor: NSColor = ColorMath.dynamicColor { dark, hc in
        baseTextColor(dark: dark, increasedContrast: hc)
    }

    private nonisolated static let dynamicSyntaxColors: [CodeSyntaxKind: NSColor] = Dictionary(
        uniqueKeysWithValues: CodeSyntaxKind.allCases.map { kind in
            (kind, ColorMath.dynamicColor { dark, hc in
                color(for: kind, dark: dark, increasedContrast: hc)
            })
        }
    )

    /// 自适应浅/深/增强对比度的动态词法高亮前景色，切换外观即时生效零滞后。
    nonisolated static func dynamicColor(for kind: CodeSyntaxKind) -> NSColor {
        dynamicSyntaxColors[kind] ?? color(for: kind, dark: false, increasedContrast: false)
    }

    /// 代码块正文基础文字色（确保标准 >= 7.0:1、增强对比度 >= 9.0:1）。
    nonisolated static func baseTextColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return increasedContrast
                ? ColorMath.oklch(l: 0.96, c: 0.006, h: 255)
                : ColorMath.oklch(l: 0.92, c: 0.008, h: 255)
        } else {
            return increasedContrast
                ? ColorMath.oklch(l: 0.16, c: 0.010, h: 255)
                : ColorMath.oklch(l: 0.24, c: 0.012, h: 255)
        }
    }

    /// 卡片背景在基准画布上的合成底色，供 WCAG 2.1 对比度测算与测试门禁复用。
    nonisolated static func effectiveCardBackground(dark: Bool, increasedContrast: Bool) -> NSColor {
        let canvas = dark ? ColorMath.darkCanvasBackground : ColorMath.lightCanvasBackground
        let overlay = cardBackgroundColor(dark: dark, increasedContrast: increasedContrast)
        return ColorMath.composite(overlay, over: canvas, dark: dark)
    }

    nonisolated static func color(for kind: CodeSyntaxKind, dark: Bool, increasedContrast: Bool) -> NSColor {
        // 统一向 Mermaid `theme.rs` 6 色低饱和 OKLCH 调性靠拢：
        // keyword → 靛紫 286°, function → 沉静蓝 252°, type → 清朗青绿 192°,
        // string → 柔和森绿 154°, number → 克制陶红 18°, attribute → 温润琥珀 64°, comment → 冷静板岩灰 255°。
        if dark {
            switch kind {
            case .keyword:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.87, c: 0.105, h: 286)
                    : ColorMath.oklch(l: 0.80, c: 0.105, h: 286)
            case .string:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.87, c: 0.100, h: 154)
                    : ColorMath.oklch(l: 0.80, c: 0.095, h: 154)
            case .comment:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.75, c: 0.012, h: 260)
                    : ColorMath.oklch(l: 0.66, c: 0.014, h: 260)
            case .number:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.87, c: 0.105, h: 18)
                    : ColorMath.oklch(l: 0.79, c: 0.108, h: 18)
            case .type:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.88, c: 0.095, h: 192)
                    : ColorMath.oklch(l: 0.81, c: 0.092, h: 192)
            case .function:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.87, c: 0.100, h: 252)
                    : ColorMath.oklch(l: 0.80, c: 0.100, h: 252)
            case .attribute:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.89, c: 0.100, h: 64)
                    : ColorMath.oklch(l: 0.82, c: 0.098, h: 64)
            }
        } else {
            switch kind {
            case .keyword:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.31, c: 0.125, h: 286)
                    : ColorMath.oklch(l: 0.43, c: 0.122, h: 286)
            case .string:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.31, c: 0.095, h: 154)
                    : ColorMath.oklch(l: 0.43, c: 0.098, h: 154)
            case .comment:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.43, c: 0.012, h: 255)
                    : ColorMath.oklch(l: 0.53, c: 0.014, h: 255)
            case .number:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.32, c: 0.115, h: 18)
                    : ColorMath.oklch(l: 0.44, c: 0.118, h: 18)
            case .type:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.31, c: 0.088, h: 192)
                    : ColorMath.oklch(l: 0.43, c: 0.090, h: 192)
            case .function:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.31, c: 0.118, h: 252)
                    : ColorMath.oklch(l: 0.43, c: 0.115, h: 252)
            case .attribute:
                return increasedContrast
                    ? ColorMath.oklch(l: 0.32, c: 0.095, h: 64)
                    : ColorMath.oklch(l: 0.44, c: 0.102, h: 64)
            }
        }
    }

    nonisolated static func cardBackgroundColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        let alpha: CGFloat
        if increasedContrast {
            alpha = dark ? 0.12 : 0.085
        } else {
            alpha = dark ? 0.065 : 0.042
        }
        return NSColor.labelColor.withAlphaComponent(alpha)
    }

    nonisolated static func cardBorderColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        let alpha: CGFloat
        if increasedContrast {
            alpha = dark ? 0.42 : 0.36
        } else {
            alpha = dark ? 0.16 : 0.12
        }
        return NSColor.separatorColor.withAlphaComponent(alpha)
    }

    nonisolated static func cardHeaderSeparatorColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        let alpha: CGFloat
        if increasedContrast {
            alpha = dark ? 0.32 : 0.28
        } else {
            alpha = dark ? 0.12 : 0.09
        }
        return NSColor.separatorColor.withAlphaComponent(alpha)
    }
}

/// 按块范围/版本快路径 + 字节预算 LRU 二级缓存词法高亮结果：
/// - 同一文档修订下相交多段落 O(1) 命中范围缓存，零重复切片与哈希；
/// - 跨修订未修改块经内容 LRU 复用，且严格受字节上限与条数上限约束。
@MainActor
final class CodeSyntaxCache {
    private struct RangeKey: Hashable {
        let location: Int
        let length: Int
        let language: String?
    }

    private struct ContentKey: Hashable {
        let body: String
        let language: String?
    }

    private struct ContentEntry {
        let spans: [CodeSyntaxSpan]
        let bytes: Int
    }

    private var rangeGeneration: UInt64 = 0
    private var rangeEntries: [RangeKey: [CodeSyntaxSpan]] = [:]
    private var contentEntries: [ContentKey: ContentEntry] = [:]
    private var contentOrder: [ContentKey] = []
    private var contentBytes = 0
    private let maxContentEntries = 128
    private let maxContentBytes = 2 * 1024 * 1024
    private let maxSingleBlockBytes = 512 * 1024

    #if DEBUG
    private(set) var bodySliceCount = 0
    #endif

    func spans(
        generation: UInt64,
        bodyRange: NSRange,
        language: String?,
        extractBody: () -> String
    ) -> [CodeSyntaxSpan] {
        guard bodyRange.length > 0 else { return [] }
        if rangeGeneration != generation {
            rangeGeneration = generation
            rangeEntries.removeAll(keepingCapacity: true)
        }
        let rangeKey = RangeKey(location: bodyRange.location, length: bodyRange.length, language: language)
        if let hit = rangeEntries[rangeKey] {
            return hit
        }
        #if DEBUG
        bodySliceCount += 1
        #endif
        let body = extractBody()
        let computed = spans(for: body, language: language)
        if rangeEntries.count >= maxContentEntries * 2 {
            rangeEntries.removeAll(keepingCapacity: true)
        }
        rangeEntries[rangeKey] = computed
        return computed
    }

    func spans(for body: String, language: String?) -> [CodeSyntaxSpan] {
        guard !body.isEmpty else { return [] }
        let bodyBytes = body.utf8.count
        if bodyBytes > maxSingleBlockBytes {
            return CodeSyntaxHighlighter.highlight(code: body, language: language)
        }
        let key = ContentKey(body: body, language: language)
        if let cached = contentEntries[key] {
            if contentOrder.last != key {
                contentOrder.removeAll { $0 == key }
                contentOrder.append(key)
            }
            return cached.spans
        }
        let computed = CodeSyntaxHighlighter.highlight(code: body, language: language)
        let entryBytes = bodyBytes + computed.count * MemoryLayout<CodeSyntaxSpan>.stride
        contentEntries[key] = ContentEntry(spans: computed, bytes: entryBytes)
        contentOrder.append(key)
        contentBytes += entryBytes
        while (contentEntries.count > maxContentEntries || contentBytes > maxContentBytes),
              contentOrder.count > 1 {
            let oldest = contentOrder.removeFirst()
            if oldest == key {
                contentOrder.append(oldest)
                break
            }
            if let removed = contentEntries.removeValue(forKey: oldest) {
                contentBytes = max(0, contentBytes - removed.bytes)
            }
        }
        return computed
    }

    func clear() {
        rangeGeneration &+= 1
        rangeEntries.removeAll(keepingCapacity: false)
        contentEntries.removeAll(keepingCapacity: false)
        contentOrder.removeAll(keepingCapacity: false)
        contentBytes = 0
    }
}

/// 代码块卡片右上角轻量原生复制按钮：不抢焦点、不展开围栏、不污染撤销栈。
@MainActor
final class CodeBlockCopyButton: NSButton {
    var onCopy: (() -> Void)?
    private var hovering = false
    private var showingCopied = false
    private var resetWorkItem: DispatchWorkItem?
    private var tracking: NSTrackingArea?

    override var acceptsFirstResponder: Bool { false }

    init() {
        super.init(frame: NSRect(x: 0, y: 0, width: 24, height: 20))
        isBordered = false
        bezelStyle = .inline
        setButtonType(.momentaryChange)
        refusesFirstResponder = true
        focusRingType = .none
        imagePosition = .imageOnly
        imageScaling = .scaleProportionallyDown
        wantsLayer = true
        layer?.cornerRadius = 4
        target = self
        action = #selector(handleClick)
        setAccessibilityIdentifier("code-block-copy")
        setAccessibilityLabel(L10n.string("Copy Code"))
        toolTip = L10n.string("Copy Code")
        updateAppearance()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        hovering = true
        updateAppearance()
    }

    override func mouseExited(with event: NSEvent) {
        hovering = false
        updateAppearance()
    }

    func showCopiedFeedback() {
        resetWorkItem?.cancel()
        showingCopied = true
        toolTip = L10n.string("Copied")
        updateAppearance()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.showingCopied = false
            self.toolTip = L10n.string("Copy Code")
            self.updateAppearance()
        }
        resetWorkItem = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2, execute: work)
    }

    func cancelFeedback() {
        resetWorkItem?.cancel()
        resetWorkItem = nil
        showingCopied = false
        toolTip = L10n.string("Copy Code")
        updateAppearance()
    }

    private func updateAppearance() {
        let symbolName = showingCopied ? "checkmark" : "doc.on.doc"
        let config = NSImage.SymbolConfiguration(pointSize: 11, weight: .medium)
        let img = NSImage(systemSymbolName: symbolName, accessibilityDescription: L10n.string("Copy Code"))?
            .withSymbolConfiguration(config)
        img?.isTemplate = true
        image = img
        if showingCopied {
            contentTintColor = .controlAccentColor
        } else if hovering {
            contentTintColor = .labelColor
        } else {
            contentTintColor = .secondaryLabelColor
        }
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        if hovering && !showingCopied {
            NSColor.labelColor.withAlphaComponent(0.08).setFill()
            NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 4, yRadius: 4).fill()
        }
        super.draw(dirtyRect)
    }

    @objc private func handleClick() {
        onCopy?()
        showCopiedFeedback()
    }
}

/// 零外部依赖多语言词法高亮器与 Markdown 围栏解析工具。
enum CodeSyntaxHighlighter {
    struct OpeningFenceInfo: Equatable, Sendable {
        let indent: String
        let fenceChar: UTF16.CodeUnit
        let fenceCount: Int
        let info: String
        let language: String?
        let isTopLevel: Bool
    }

    struct ClosingFenceInfo: Equatable, Sendable {
        let indent: String
        let fenceCount: Int
        let isTopLevel: Bool
    }

    /// 解析 Markdown 围栏开行（兼容顶层 0–3 空格缩进、引用 `>` 及列表前缀）。
    nonisolated static func parseOpeningFence(line: String) -> OpeningFenceInfo? {
        let stripped = stripLineEndings(line)
        // 检查是否为纯粹顶层围栏（0–3 空格缩进，无 `>` 或列表标记）。
        let topSpaceCount = stripped.prefix { $0 == " " }.count
        if topSpaceCount <= 3 {
            let afterSpaces = stripped.dropFirst(topSpaceCount)
            if let first = afterSpaces.first, first == "`" || first == "~" {
                let fenceUnit: UTF16.CodeUnit = first == "`" ? 0x60 : 0x7E
                let count = afterSpaces.prefix { $0 == first }.count
                if count >= 3 {
                    let info = String(afterSpaces.dropFirst(count))
                    // CommonMark：反引号围栏 info string 中不得包含反引号。
                    if first == "`" && info.contains("`") { return nil }
                    let language = extractLanguageToken(from: info)
                    return OpeningFenceInfo(
                        indent: String(repeating: " ", count: topSpaceCount),
                        fenceChar: fenceUnit,
                        fenceCount: count,
                        info: info,
                        language: language,
                        isTopLevel: true
                    )
                }
            }
        }
        // 容器前缀（引用 `>` / 列表项内嵌围栏）。
        var s = stripped[...]
        while true {
            let trimmed = s.drop { $0 == " " || $0 == "\t" }
            if trimmed.first == ">" {
                s = trimmed.dropFirst()
                continue
            }
            s = trimmed
            break
        }
        if s.hasPrefix("- ") || s.hasPrefix("* ") || s.hasPrefix("+ ") {
            s = s.dropFirst(2).drop { $0 == " " || $0 == "\t" }
        } else {
            let digits = s.prefix { $0.isASCII && $0.isNumber }
            if !digits.isEmpty {
                let after = s.dropFirst(digits.count)
                if after.hasPrefix(". ") || after.hasPrefix(") ") {
                    s = after.dropFirst(2).drop { $0 == " " || $0 == "\t" }
                }
            }
        }
        guard let first = s.first, first == "`" || first == "~" else { return nil }
        let count = s.prefix { $0 == first }.count
        guard count >= 3 else { return nil }
        let info = String(s.dropFirst(count))
        if first == "`" && info.contains("`") { return nil }
        let fenceUnit: UTF16.CodeUnit = first == "`" ? 0x60 : 0x7E
        return OpeningFenceInfo(
            indent: "",
            fenceChar: fenceUnit,
            fenceCount: count,
            info: info,
            language: extractLanguageToken(from: info),
            isTopLevel: false
        )
    }

    /// 解析闭围栏行，校验围栏字符一致、数量 >= `minCount` 且尾随仅为空白。
    nonisolated static func parseClosingFence(
        line: String,
        fenceChar: UTF16.CodeUnit,
        minCount: Int
    ) -> ClosingFenceInfo? {
        let stripped = stripLineEndings(line)
        let target: Character = fenceChar == 0x60 ? "`" : "~"
        let topSpaceCount = stripped.prefix { $0 == " " }.count
        if topSpaceCount <= 3 {
            let rest = stripped.dropFirst(topSpaceCount)
            let count = rest.prefix { $0 == target }.count
            if count >= minCount && rest.dropFirst(count).allSatisfy({ $0 == " " || $0 == "\t" }) {
                return ClosingFenceInfo(
                    indent: String(repeating: " ", count: topSpaceCount),
                    fenceCount: count,
                    isTopLevel: true
                )
            }
        }
        // 容器内闭围栏（兼容引用 `>` 与空白前缀）。
        let afterContainer = stripped.drop { $0 == ">" || $0 == " " || $0 == "\t" }
        let count = afterContainer.prefix { $0 == target }.count
        guard count >= minCount && afterContainer.dropFirst(count).allSatisfy({ $0 == " " || $0 == "\t" }) else {
            return nil
        }
        return ClosingFenceInfo(indent: "", fenceCount: count, isTopLevel: false)
    }

    /// 从 Markdown 围栏起始行提取语言标识；无标注或非围栏行返回 `nil`。
    nonisolated static func extractFenceLanguage(openingLine: String) -> String? {
        parseOpeningFence(line: openingLine)?.language
    }

    /// 返回围栏字符在单行中的 UTF-16 起始偏移（跳过容器前缀 `>`、列表标记与空白），非围栏行返回 `nil`。
    nonisolated static func openingFenceOffset(in line: String) -> Int? {
        let stripped = stripLineEndings(line)
        guard parseOpeningFence(line: stripped) != nil else { return nil }
        let topSpaceCount = stripped.prefix { $0 == " " }.count
        if topSpaceCount <= 3 {
            let afterSpaces = stripped.dropFirst(topSpaceCount)
            if let first = afterSpaces.first, first == "`" || first == "~" {
                let count = afterSpaces.prefix { $0 == first }.count
                if count >= 3 {
                    return stripped[..<afterSpaces.startIndex].utf16.count
                }
            }
        }
        var s = stripped[...]
        while true {
            let trimmed = s.drop { $0 == " " || $0 == "\t" }
            if trimmed.first == ">" {
                s = trimmed.dropFirst()
                continue
            }
            s = trimmed
            break
        }
        if s.hasPrefix("- ") || s.hasPrefix("* ") || s.hasPrefix("+ ") {
            s = s.dropFirst(2).drop { $0 == " " || $0 == "\t" }
        } else {
            let digits = s.prefix { $0.isASCII && $0.isNumber }
            if !digits.isEmpty {
                let after = s.dropFirst(digits.count)
                if after.hasPrefix(". ") || after.hasPrefix(") ") {
                    s = after.dropFirst(2).drop { $0 == " " || $0 == "\t" }
                }
            }
        }
        guard let first = s.first, first == "`" || first == "~" else { return nil }
        return stripped[..<s.startIndex].utf16.count
    }

    /// 检查给定源码片段中是否包含至少一条合法闭围栏行（用于区分同容器内无空行紧邻的两个围栏代码块）。
    nonisolated static func containsClosingFence(
        in text: String,
        fenceChar: UTF16.CodeUnit,
        minCount: Int
    ) -> Bool {
        var found = false
        text.enumerateLines { line, stop in
            if parseClosingFence(line: line, fenceChar: fenceChar, minCount: minCount) != nil {
                found = true
                stop = true
            }
        }
        return found
    }

    /// 从围栏代码块正文起始偏移向前最多回溯 4 行定位起始围栏行（跳过空行与引用 `>` 前缀）。
    nonisolated static func findOpeningFenceLine(
        in source: NSString,
        blockStart: Int,
        bodyStart: Int
    ) -> (offset: Int, line: String)? {
        guard blockStart >= 0, blockStart <= source.length else { return nil }
        let effectiveBody = min(max(blockStart, bodyStart), source.length)
        if effectiveBody > blockStart {
            var end = effectiveBody
            for _ in 0..<4 {
                while end > blockStart {
                    let ch = source.character(at: end - 1)
                    if ch == 0x0A || ch == 0x0D { end -= 1 } else { break }
                }
                guard end > blockStart else { break }
                let lineRange = source.lineRange(for: NSRange(location: end - 1, length: 0))
                let start = max(blockStart, lineRange.location)
                let line = source.substring(with: NSRange(location: start, length: end - start))
                let trimmed = line.drop { $0 == " " || $0 == "\t" || $0 == ">" }
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                if trimmed.isEmpty {
                    end = start
                    continue
                }
                if parseOpeningFence(line: line) != nil {
                    return (start, line)
                }
                return nil
            }
        }
        // 仅当正文起点与块起点重合时直接检查 blockStart 所在行，避免容器内第 2 个代码块误匹配块首第 1 个开围栏。
        if effectiveBody == blockStart, blockStart < source.length {
            let blockLineRange = source.lineRange(for: NSRange(location: blockStart, length: 0))
            let blockLine = source.substring(with: blockLineRange)
            if parseOpeningFence(line: blockLine) != nil {
                return (blockLineRange.location, blockLine)
            }
        }
        return nil
    }

    /// 检测代码正文每行开头（允许前导空白）连续出现的同字符围栏最大长度，用于围栏碰撞自动扩容。
    nonisolated static func maxBodyFenceRun(in body: String, fenceChar: UTF16.CodeUnit) -> Int {
        let target: Character = fenceChar == 0x60 ? "`" : "~"
        var maxRun = 0
        body.enumerateLines { line, _ in
            let afterSpaces = line.drop { $0 == " " }
            guard afterSpaces.first == target else { return }
            let leadingSpaces = line.count - afterSpaces.count
            guard leadingSpaces <= 3 else { return }
            let run = afterSpaces.prefix { $0 == target }.count
            if run > maxRun { maxRun = run }
        }
        return maxRun
    }

    /// 供复制按钮使用：去掉紧邻闭围栏前的单个行尾换行符，保留纯代码正文。
    nonisolated static func copyableBody(from rawBody: String) -> String {
        if rawBody.hasSuffix("\r\n") {
            return String(rawBody.dropLast(2))
        }
        if rawBody.hasSuffix("\n") || rawBody.hasSuffix("\r") {
            return String(rawBody.dropLast())
        }
        return rawBody
    }

    private nonisolated static func stripLineEndings(_ line: String) -> String {
        var end = line.endIndex
        while end > line.startIndex {
            let prev = line.index(before: end)
            if line[prev] == "\n" || line[prev] == "\r" {
                end = prev
            } else {
                break
            }
        }
        return String(line[..<end])
    }

    private nonisolated static func extractLanguageToken(from info: String) -> String? {
        let trimmed = info.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let token = trimmed.prefix { ch in
            !ch.isWhitespace && ch != "," && ch != ";" && ch != "{"
        }
        return token.isEmpty ? nil : String(token)
    }

    // MARK: - 主词法扫描入口

    /// 对代码正文执行零外部依赖轻量词法高亮，返回按起点升序排列的 UTF-16 `NSRange` 语义区间。
    nonisolated static func highlight(code: String, language: String?) -> [CodeSyntaxSpan] {
        guard !code.isEmpty else { return [] }
        let lang = CodeLanguage.from(label: language)
        switch lang {
        case .html: return highlightHTML(code)
        case .css: return highlightCSS(code)
        case .toml: return highlightTOML(code)
        case .yaml: return highlightYAML(code)
        case .json: return highlightJSON(code)
        case .shell: return highlightShell(code)
        default: return highlightCodeFamily(code, lang: lang)
        }
    }

    // MARK: - 高速 UTF-16 扫描器

    private struct UTF16Scanner {
        let units: [UTF16.CodeUnit]
        var pos: Int = 0

        nonisolated init(_ string: String) {
            self.units = Array(string.utf16)
        }

        nonisolated var isEOF: Bool { pos >= units.count }

        nonisolated func peek(_ offset: Int = 0) -> UTF16.CodeUnit? {
            let idx = pos + offset
            return idx < units.count ? units[idx] : nil
        }

        nonisolated func startsWith(_ ascii: [UTF16.CodeUnit]) -> Bool {
            guard pos + ascii.count <= units.count else { return false }
            for i in 0..<ascii.count {
                if units[pos + i] != ascii[i] { return false }
            }
            return true
        }

        @discardableResult
        nonisolated mutating func bump() -> UTF16.CodeUnit? {
            guard pos < units.count else { return nil }
            let u = units[pos]
            pos += 1
            return u
        }

        nonisolated mutating func advance(_ count: Int) {
            pos = min(units.count, pos + count)
        }

        nonisolated mutating func consumeToEOL() {
            while pos < units.count && units[pos] != 0x0A {
                pos += 1
            }
        }

        nonisolated mutating func consumeUntil(_ delim: [UTF16.CodeUnit]) {
            while pos < units.count {
                if startsWith(delim) {
                    pos += delim.count
                    return
                }
                pos += 1
            }
        }

        nonisolated mutating func consumeQuoted(_ quote: UTF16.CodeUnit, multiline: Bool) {
            pos += 1
            while pos < units.count {
                let ch = units[pos]
                pos += 1
                if ch == 0x5C { // '\'
                    if pos < units.count { pos += 1 }
                    continue
                }
                if ch == quote { return }
                if !multiline && ch == 0x0A { return }
            }
        }

        nonisolated mutating func consumeTripleQuoted(_ quote: UTF16.CodeUnit) {
            pos += 3
            while pos < units.count {
                if pos + 2 < units.count && units[pos] == quote && units[pos + 1] == quote && units[pos + 2] == quote {
                    pos += 3
                    return
                }
                let ch = units[pos]
                pos += 1
                if ch == 0x5C && pos < units.count {
                    pos += 1
                }
            }
        }

        nonisolated mutating func consumeNumber(allowCSSUnit: Bool) {
            if pos + 1 < units.count && units[pos] == 0x30 { // '0'
                let n = units[pos + 1]
                if n == 0x78 || n == 0x58 || n == 0x62 || n == 0x42 || n == 0x6F || n == 0x4F {
                    pos += 2
                    while let ch = peek(), isASCIIHexDigit(ch) || ch == 0x5F { pos += 1 }
                    consumeNumberSuffix(allowCSSUnit: allowCSSUnit)
                    return
                }
            }
            while let ch = peek(), isASCIIDigit(ch) || ch == 0x5F { pos += 1 }
            if peek() == 0x2E, let after = peek(1), isASCIIDigit(after) { // '.'
                pos += 1
                while let ch = peek(), isASCIIDigit(ch) || ch == 0x5F { pos += 1 }
            }
            if let e = peek(), e == 0x65 || e == 0x45 { // 'e' / 'E'
                let next = peek(1)
                let validExp: Bool
                if next == 0x2B || next == 0x2D { // '+' / '-'
                    validExp = peek(2).map(isASCIIDigit) ?? false
                } else {
                    validExp = next.map(isASCIIDigit) ?? false
                }
                if validExp {
                    pos += 1
                    if let sign = peek(), sign == 0x2B || sign == 0x2D { pos += 1 }
                    while let ch = peek(), isASCIIDigit(ch) || ch == 0x5F { pos += 1 }
                }
            }
            consumeNumberSuffix(allowCSSUnit: allowCSSUnit)
        }

        private nonisolated mutating func consumeNumberSuffix(allowCSSUnit: Bool) {
            if allowCSSUnit {
                if peek() == 0x25 { // '%'
                    pos += 1
                } else {
                    while let ch = peek(), isASCIIAlpha(ch) { pos += 1 }
                }
            } else {
                while let ch = peek(), isASCIIAlnum(ch) || ch == 0x5F { pos += 1 }
            }
        }

        nonisolated func sliceString(from start: Int, to end: Int) -> String {
            String(decoding: units[start..<end], as: UTF16.self)
        }

        nonisolated func nextNonSpaceOrTab() -> UTF16.CodeUnit? {
            var idx = pos
            while idx < units.count {
                let u = units[idx]
                if u != 0x20 && u != 0x09 { return u }
                idx += 1
            }
            return nil
        }
    }

    private nonisolated static func isASCIIDigit(_ u: UTF16.CodeUnit) -> Bool {
        u >= 0x30 && u <= 0x39
    }

    private nonisolated static func isASCIIHexDigit(_ u: UTF16.CodeUnit) -> Bool {
        isASCIIDigit(u) || (u >= 0x41 && u <= 0x46) || (u >= 0x61 && u <= 0x66)
    }

    private nonisolated static func isASCIIAlpha(_ u: UTF16.CodeUnit) -> Bool {
        (u >= 0x41 && u <= 0x5A) || (u >= 0x61 && u <= 0x7A)
    }

    private nonisolated static func isASCIIAlnum(_ u: UTF16.CodeUnit) -> Bool {
        isASCIIAlpha(u) || isASCIIDigit(u)
    }

    private nonisolated static func isASCIIWhitespace(_ u: UTF16.CodeUnit) -> Bool {
        u == 0x20 || u == 0x09 || u == 0x0A || u == 0x0D || u == 0x0B || u == 0x0C
    }

    private nonisolated static func isIdentStart(_ u: UTF16.CodeUnit) -> Bool {
        isASCIIAlpha(u) || u == 0x5F
    }

    private nonisolated static func isIdentContinue(_ u: UTF16.CodeUnit) -> Bool {
        isASCIIAlnum(u) || u == 0x5F
    }

    private nonisolated static func isPascalCase(_ units: [UTF16.CodeUnit], start: Int, end: Int) -> Bool {
        guard end > start else { return false }
        let first = units[start]
        guard first >= 0x41 && first <= 0x5A else { return false }
        for idx in (start + 1)..<end {
            let u = units[idx]
            if u >= 0x61 && u <= 0x7A { return true }
        }
        return false
    }

    private nonisolated static func pushSpan(
        _ spans: inout [CodeSyntaxSpan],
        start: Int,
        end: Int,
        kind: CodeSyntaxKind
    ) {
        if end > start {
            spans.append(CodeSyntaxSpan(range: NSRange(location: start, length: end - start), kind: kind))
        }
    }

    // MARK: - 类 C / 脚本 / 通用语言族

    private nonisolated static func highlightCodeFamily(_ code: String, lang: CodeLanguage) -> [CodeSyntaxSpan] {
        var s = UTF16Scanner(code)
        var spans: [CodeSyntaxSpan] = []
        var atLineStart = true
        var prevDeclFn = false

        while !s.isEOF {
            let start = s.pos
            guard let ch = s.peek() else { break }

            if ch == 0x0A { // '\n'
                s.bump()
                atLineStart = true
                prevDeclFn = false
                continue
            }
            if isASCIIWhitespace(ch) {
                s.bump()
                continue
            }

            // 注释
            if lang == .sql && ch == 0x2D && s.peek(1) == 0x2D { // "--"
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                atLineStart = false
                continue
            }
            if (lang == .python || lang == .generic) && ch == 0x23 { // '#'
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                atLineStart = false
                continue
            }
            if lang != .python && ch == 0x2F && s.peek(1) == 0x2F { // "//"
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                atLineStart = false
                continue
            }
            if lang != .python && ch == 0x2F && s.peek(1) == 0x2A { // "/*"
                s.advance(2)
                s.consumeUntil([0x2A, 0x2F]) // "*/"
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                atLineStart = false
                continue
            }

            // Rust 属性 `#[...]` / `#![...]`
            if lang == .rust && ch == 0x23 && (s.peek(1) == 0x5B || (s.peek(1) == 0x21 && s.peek(2) == 0x5B)) {
                var depth = 0
                while let c = s.bump() {
                    if c == 0x5B { depth += 1 }
                    else if c == 0x5D {
                        depth = max(0, depth - 1)
                        if depth == 0 { break }
                    } else if c == 0x0A && depth == 0 { break }
                }
                pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                atLineStart = false
                continue
            }

            // C / C++ 预处理指令
            if (lang == .c || lang == .cpp) && atLineStart && ch == 0x23 {
                s.bump()
                while let c = s.peek(), c == 0x20 || c == 0x09 { s.bump() }
                while let c = s.peek(), isIdentContinue(c) { s.bump() }
                pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                atLineStart = false
                continue
            }

            // 装饰器 / 注解
            if (lang == .python || lang == .jsTs || lang == .java || lang == .swift) && ch == 0x40 { // '@'
                s.bump()
                while let c = s.peek(), isIdentContinue(c) || c == 0x2E { s.bump() }
                if s.pos > start + 1 {
                    pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                }
                atLineStart = false
                continue
            }

            // Swift 多行三引号字符串 `"""..."""`
            if lang == .swift && ch == 0x22 && s.peek(1) == 0x22 && s.peek(2) == 0x22 {
                s.consumeTripleQuoted(0x22)
                pushSpan(&spans, start: start, end: s.pos, kind: .string)
                atLineStart = false
                continue
            }

            // Python 三引号与前缀字符串
            if lang == .python {
                if ch == 0x22 && s.peek(1) == 0x22 && s.peek(2) == 0x22 {
                    s.consumeTripleQuoted(0x22)
                    pushSpan(&spans, start: start, end: s.pos, kind: .string)
                    atLineStart = false
                    continue
                }
                if ch == 0x27 && s.peek(1) == 0x27 && s.peek(2) == 0x27 {
                    s.consumeTripleQuoted(0x27)
                    pushSpan(&spans, start: start, end: s.pos, kind: .string)
                    atLineStart = false
                    continue
                }
                let prefixLen = pythonStringPrefixLength(in: s)
                if prefixLen > 0 {
                    s.advance(prefixLen)
                    if let q = s.peek() {
                        if s.peek(1) == q && s.peek(2) == q {
                            s.consumeTripleQuoted(q)
                        } else {
                            s.consumeQuoted(q, multiline: false)
                        }
                    }
                    pushSpan(&spans, start: start, end: s.pos, kind: .string)
                    atLineStart = false
                    continue
                }
            }

            // Rust 原始字符串 `r#"..."#`、字节字符串 `b"..."`、字符与 lifetime `'a`
            if lang == .rust {
                if let hashes = rustRawStringHashes(in: s) {
                    s.advance(1 + hashes + 1) // r + ### + "
                    var closing: [UTF16.CodeUnit] = [0x22]
                    if hashes > 0 { closing.append(contentsOf: repeatElement(0x23, count: hashes)) }
                    s.consumeUntil(closing)
                    pushSpan(&spans, start: start, end: s.pos, kind: .string)
                    atLineStart = false
                    continue
                }
                if ch == 0x62 && s.peek(1) == 0x22 { // b"
                    s.bump()
                    s.consumeQuoted(0x22, multiline: true)
                    pushSpan(&spans, start: start, end: s.pos, kind: .string)
                    atLineStart = false
                    continue
                }
                if ch == 0x27 { // '\''
                    if let kind = consumeRustTick(&s) {
                        pushSpan(&spans, start: start, end: s.pos, kind: kind)
                    }
                    atLineStart = false
                    continue
                }
            }

            // 常规字符串与模板字符串
            if ch == 0x22
                || (ch == 0x27 && lang != .rust)
                || (ch == 0x60 && (lang == .jsTs || lang == .go)) {
                let multiline = ch == 0x60 || lang == .rust || lang == .sql
                s.consumeQuoted(ch, multiline: multiline)
                pushSpan(&spans, start: start, end: s.pos, kind: .string)
                atLineStart = false
                prevDeclFn = false
                continue
            }

            // 数字
            if isASCIIDigit(ch) {
                s.consumeNumber(allowCSSUnit: false)
                pushSpan(&spans, start: start, end: s.pos, kind: .number)
                atLineStart = false
                prevDeclFn = false
                continue
            }

            // 标识符、关键字、内置类型、宏、函数名
            if isIdentStart(ch) {
                while let c = s.peek(), isIdentContinue(c) { s.bump() }
                if lang == .rust && s.peek() == 0x21 { // '!'
                    s.bump()
                    pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                    atLineStart = false
                    prevDeclFn = false
                    continue
                }
                let word = s.sliceString(from: start, to: s.pos)
                let nextNonWS = s.nextNonSpaceOrTab()
                if isKeyword(lang: lang, word: word) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .keyword)
                    prevDeclFn = word == "fn" || word == "def" || word == "func" || word == "function"
                } else if isBuiltinType(lang: lang, word: word) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .type)
                    prevDeclFn = false
                } else if prevDeclFn || nextNonWS == 0x28 { // '('
                    pushSpan(&spans, start: start, end: s.pos, kind: .function)
                    prevDeclFn = false
                } else if isPascalCase(s.units, start: start, end: s.pos) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .type)
                    prevDeclFn = false
                } else {
                    prevDeclFn = false
                }
                atLineStart = false
                continue
            }

            s.bump()
            atLineStart = false
            if ch != 0x20 && ch != 0x09 {
                prevDeclFn = false
            }
        }
        return spans
    }

    private nonisolated static func pythonStringPrefixLength(in s: UTF16Scanner) -> Int {
        func isPrefixChar(_ u: UTF16.CodeUnit) -> Bool {
            switch u {
            case 0x66, 0x46, 0x72, 0x52, 0x62, 0x42, 0x75, 0x55: return true // f/r/b/u
            default: return false
            }
        }
        for len in [2, 1] {
            guard let quote = s.peek(len), quote == 0x22 || quote == 0x27 else { continue }
            var ok = true
            for i in 0..<len {
                guard let u = s.peek(i), isPrefixChar(u) else { ok = false; break }
            }
            if ok { return len }
        }
        return 0
    }

    private nonisolated static func rustRawStringHashes(in s: UTF16Scanner) -> Int? {
        guard s.peek() == 0x72 else { return nil } // 'r'
        var hashes = 0
        while s.peek(1 + hashes) == 0x23 { hashes += 1 }
        return s.peek(1 + hashes) == 0x22 ? hashes : nil
    }

    private nonisolated static func consumeRustTick(_ s: inout UTF16Scanner) -> CodeSyntaxKind? {
        guard s.peek() == 0x27 else { return nil }
        guard let next = s.peek(1) else { s.bump(); return nil }
        if next == 0x5C { // '\'
            s.advance(2)
            while let c = s.bump() {
                if c == 0x27 || c == 0x0A { break }
            }
            return .string
        }
        if next != 0x27 && next != 0x0A {
            if s.peek(2) == 0x27 {
                s.advance(3)
                return .string
            }
            if isIdentStart(next) {
                s.bump()
                while let ch = s.peek(), isIdentContinue(ch) { s.bump() }
                return .attribute
            }
        }
        s.bump()
        return nil
    }

    // MARK: - Shell / JSON / TOML / YAML / HTML / CSS

    private nonisolated static func highlightShell(_ code: String) -> [CodeSyntaxSpan] {
        var s = UTF16Scanner(code)
        var spans: [CodeSyntaxSpan] = []
        var prevWSOrStart = true

        while !s.isEOF {
            let start = s.pos
            guard let ch = s.peek() else { break }
            if isASCIIWhitespace(ch) {
                s.bump()
                prevWSOrStart = true
                continue
            }
            if ch == 0x23 && prevWSOrStart { // '#'
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                prevWSOrStart = false
                continue
            }
            if ch == 0x22 || ch == 0x27 || ch == 0x60 {
                s.consumeQuoted(ch, multiline: false)
                pushSpan(&spans, start: start, end: s.pos, kind: .string)
                prevWSOrStart = false
                continue
            }
            if ch == 0x24 { // '$'
                s.bump()
                if s.peek() == 0x7B { // '{'
                    s.bump()
                    while let c = s.bump() {
                        if c == 0x7D || c == 0x0A { break }
                    }
                } else {
                    while let c = s.peek(),
                          isIdentContinue(c) || c == 0x3F || c == 0x40 || c == 0x2A || c == 0x23 || c == 0x21 {
                        s.bump()
                    }
                }
                pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                prevWSOrStart = false
                continue
            }
            if ch == 0x2D && prevWSOrStart, let next = s.peek(1), isASCIIAlnum(next) || next == 0x2D {
                while let c = s.peek(), isASCIIAlnum(c) || c == 0x2D || c == 0x5F { s.bump() }
                pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                prevWSOrStart = false
                continue
            }
            if isASCIIDigit(ch) && prevWSOrStart {
                s.consumeNumber(allowCSSUnit: false)
                pushSpan(&spans, start: start, end: s.pos, kind: .number)
                prevWSOrStart = false
                continue
            }
            if isIdentStart(ch) {
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D { s.bump() }
                let word = s.sliceString(from: start, to: s.pos)
                if s.peek() == 0x3D { // '='
                    pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                } else if isKeyword(lang: .shell, word: word) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .keyword)
                } else if shellBuiltins.contains(word) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .function)
                }
                prevWSOrStart = false
                continue
            }
            s.bump()
            prevWSOrStart = ch == 0x3B || ch == 0x7C || ch == 0x26 || ch == 0x28 || ch == 0x7B
        }
        return spans
    }

    private nonisolated static func highlightJSON(_ code: String) -> [CodeSyntaxSpan] {
        var s = UTF16Scanner(code)
        var spans: [CodeSyntaxSpan] = []

        while !s.isEOF {
            let start = s.pos
            guard let ch = s.peek() else { break }
            if isASCIIWhitespace(ch) { s.bump(); continue }
            if ch == 0x2F && s.peek(1) == 0x2F {
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                continue
            }
            if ch == 0x2F && s.peek(1) == 0x2A {
                s.advance(2)
                s.consumeUntil([0x2A, 0x2F])
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                continue
            }
            if ch == 0x22 {
                s.consumeQuoted(0x22, multiline: false)
                let kind: CodeSyntaxKind = s.nextNonSpaceOrTab() == 0x3A ? .attribute : .string
                pushSpan(&spans, start: start, end: s.pos, kind: kind)
                continue
            }
            if isASCIIDigit(ch) || (ch == 0x2D && s.peek(1).map(isASCIIDigit) == true) {
                if ch == 0x2D { s.bump() }
                s.consumeNumber(allowCSSUnit: false)
                pushSpan(&spans, start: start, end: s.pos, kind: .number)
                continue
            }
            if isIdentStart(ch) {
                while let c = s.peek(), isIdentContinue(c) { s.bump() }
                let word = s.sliceString(from: start, to: s.pos)
                if isKeyword(lang: .json, word: word) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .keyword)
                }
                continue
            }
            s.bump()
        }
        return spans
    }

    private nonisolated static func highlightTOML(_ code: String) -> [CodeSyntaxSpan] {
        var s = UTF16Scanner(code)
        var spans: [CodeSyntaxSpan] = []
        var atLineStart = true

        while !s.isEOF {
            let start = s.pos
            guard let ch = s.peek() else { break }
            if ch == 0x0A { s.bump(); atLineStart = true; continue }
            if isASCIIWhitespace(ch) { s.bump(); continue }
            if ch == 0x23 {
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                atLineStart = false
                continue
            }
            if atLineStart && ch == 0x5B { // '['
                while let c = s.bump() {
                    if c == 0x0A { break }
                    if c == 0x5D && s.peek() != 0x5D { break }
                }
                pushSpan(&spans, start: start, end: s.pos, kind: .type)
                atLineStart = false
                continue
            }
            if ch == 0x22 && s.peek(1) == 0x22 && s.peek(2) == 0x22 {
                s.consumeTripleQuoted(0x22)
                pushSpan(&spans, start: start, end: s.pos, kind: .string)
                atLineStart = false
                continue
            }
            if ch == 0x27 && s.peek(1) == 0x27 && s.peek(2) == 0x27 {
                s.consumeTripleQuoted(0x27)
                pushSpan(&spans, start: start, end: s.pos, kind: .string)
                atLineStart = false
                continue
            }
            if ch == 0x22 || ch == 0x27 {
                s.consumeQuoted(ch, multiline: false)
                let kind: CodeSyntaxKind = (atLineStart && s.nextNonSpaceOrTab() == 0x3D) ? .attribute : .string
                pushSpan(&spans, start: start, end: s.pos, kind: kind)
                atLineStart = false
                continue
            }
            if isASCIIDigit(ch) {
                s.consumeNumber(allowCSSUnit: false)
                pushSpan(&spans, start: start, end: s.pos, kind: .number)
                atLineStart = false
                continue
            }
            if isIdentStart(ch) {
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D || c == 0x2E { s.bump() }
                let word = s.sliceString(from: start, to: s.pos)
                if s.nextNonSpaceOrTab() == 0x3D {
                    pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                } else if isKeyword(lang: .toml, word: word) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .keyword)
                }
                atLineStart = false
                continue
            }
            s.bump()
            atLineStart = false
        }
        return spans
    }

    private nonisolated static func highlightYAML(_ code: String) -> [CodeSyntaxSpan] {
        var s = UTF16Scanner(code)
        var spans: [CodeSyntaxSpan] = []
        var expectKey = true

        while !s.isEOF {
            let start = s.pos
            guard let ch = s.peek() else { break }
            if ch == 0x0A { s.bump(); expectKey = true; continue }
            if isASCIIWhitespace(ch) { s.bump(); continue }
            if ch == 0x23 {
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                expectKey = false
                continue
            }
            if expectKey && ch == 0x2D && s.peek(1) == 0x20 {
                s.bump()
                continue
            }
            if ch == 0x22 || ch == 0x27 {
                s.consumeQuoted(ch, multiline: false)
                let kind: CodeSyntaxKind
                if expectKey && s.nextNonSpaceOrTab() == 0x3A {
                    expectKey = false
                    kind = .attribute
                } else {
                    kind = .string
                }
                pushSpan(&spans, start: start, end: s.pos, kind: kind)
                continue
            }
            if expectKey && (isIdentStart(ch) || isASCIIDigit(ch)) {
                let saved = s.pos
                while let c = s.peek(), c != 0x3A && c != 0x0A && c != 0x23 { s.bump() }
                if s.peek() == 0x3A, s.peek(1).map(isASCIIWhitespace) ?? true {
                    var keyEnd = s.pos
                    while keyEnd > saved && (s.units[keyEnd - 1] == 0x20 || s.units[keyEnd - 1] == 0x09) {
                        keyEnd -= 1
                    }
                    pushSpan(&spans, start: saved, end: keyEnd, kind: .attribute)
                    s.bump() // ':'
                    expectKey = false
                    continue
                }
                s.pos = saved
            }
            if isASCIIDigit(ch) || (ch == 0x2D && s.peek(1).map(isASCIIDigit) == true) {
                if ch == 0x2D { s.bump() }
                s.consumeNumber(allowCSSUnit: false)
                pushSpan(&spans, start: start, end: s.pos, kind: .number)
                expectKey = false
                continue
            }
            if isIdentStart(ch) {
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D { s.bump() }
                let word = s.sliceString(from: start, to: s.pos)
                if isKeyword(lang: .yaml, word: word) {
                    pushSpan(&spans, start: start, end: s.pos, kind: .keyword)
                }
                expectKey = false
                continue
            }
            s.bump()
            expectKey = false
        }
        return spans
    }

    private nonisolated static func highlightHTML(_ code: String) -> [CodeSyntaxSpan] {
        var s = UTF16Scanner(code)
        var spans: [CodeSyntaxSpan] = []
        var inTag = false
        var expectTagName = false

        while !s.isEOF {
            let start = s.pos
            guard let ch = s.peek() else { break }
            if s.startsWith([0x3C, 0x21, 0x2D, 0x2D]) { // "<!--"
                s.advance(4)
                s.consumeUntil([0x2D, 0x2D, 0x3E]) // "-->"
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                continue
            }
            if !inTag {
                if ch == 0x3C { // '<'
                    s.bump()
                    if let next = s.peek(), next == 0x2F || next == 0x21 { s.bump() }
                    inTag = true
                    expectTagName = true
                } else {
                    s.bump()
                }
                continue
            }
            if ch == 0x3E { // '>'
                s.bump()
                inTag = false
                expectTagName = false
                continue
            }
            if isASCIIWhitespace(ch) { s.bump(); continue }
            if ch == 0x22 || ch == 0x27 {
                s.consumeQuoted(ch, multiline: true)
                pushSpan(&spans, start: start, end: s.pos, kind: .string)
                expectTagName = false
                continue
            }
            if isIdentStart(ch) {
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D || c == 0x3A { s.bump() }
                let kind: CodeSyntaxKind
                if expectTagName {
                    expectTagName = false
                    kind = .keyword
                } else {
                    kind = .attribute
                }
                pushSpan(&spans, start: start, end: s.pos, kind: kind)
                continue
            }
            s.bump()
        }
        return spans
    }

    private nonisolated static func highlightCSS(_ code: String) -> [CodeSyntaxSpan] {
        var s = UTF16Scanner(code)
        var spans: [CodeSyntaxSpan] = []
        var inBlock = false

        while !s.isEOF {
            let start = s.pos
            guard let ch = s.peek() else { break }
            if isASCIIWhitespace(ch) { s.bump(); continue }
            if ch == 0x2F && s.peek(1) == 0x2A {
                s.advance(2)
                s.consumeUntil([0x2A, 0x2F])
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                continue
            }
            if ch == 0x2F && s.peek(1) == 0x2F {
                s.consumeToEOL()
                pushSpan(&spans, start: start, end: s.pos, kind: .comment)
                continue
            }
            if ch == 0x7B { s.bump(); inBlock = true; continue }
            if ch == 0x7D { s.bump(); inBlock = false; continue }
            if ch == 0x22 || ch == 0x27 {
                s.consumeQuoted(ch, multiline: false)
                pushSpan(&spans, start: start, end: s.pos, kind: .string)
                continue
            }
            if ch == 0x40 { // '@'
                s.bump()
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D { s.bump() }
                pushSpan(&spans, start: start, end: s.pos, kind: .keyword)
                continue
            }
            if ch == 0x23 { // '#'
                s.bump()
                let hexStart = s.pos
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D { s.bump() }
                let tailLen = s.pos - hexStart
                let isHexColor = inBlock
                    && (tailLen == 3 || tailLen == 4 || tailLen == 6 || tailLen == 8)
                    && (hexStart..<s.pos).allSatisfy { isASCIIHexDigit(s.units[$0]) }
                pushSpan(&spans, start: start, end: s.pos, kind: isHexColor ? .number : .type)
                continue
            }
            if !inBlock && ch == 0x2E { // '.'
                s.bump()
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D { s.bump() }
                if s.pos > start + 1 {
                    pushSpan(&spans, start: start, end: s.pos, kind: .type)
                }
                continue
            }
            if isASCIIDigit(ch) {
                s.consumeNumber(allowCSSUnit: true)
                pushSpan(&spans, start: start, end: s.pos, kind: .number)
                continue
            }
            if isIdentStart(ch) || (inBlock && ch == 0x2D) {
                while let c = s.peek(), isIdentContinue(c) || c == 0x2D { s.bump() }
                let next = s.nextNonSpaceOrTab()
                if next == 0x28 { // '('
                    pushSpan(&spans, start: start, end: s.pos, kind: .function)
                } else if inBlock && next == 0x3A { // ':'
                    pushSpan(&spans, start: start, end: s.pos, kind: .attribute)
                } else if !inBlock {
                    pushSpan(&spans, start: start, end: s.pos, kind: .type)
                }
                continue
            }
            s.bump()
        }
        return spans
    }

    // MARK: - 关键字与内置类型词表

    private nonisolated static let rustKeywords: Set<String> = [
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
        "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
        "trait", "true", "type", "unsafe", "use", "where", "while",
    ]
    private nonisolated static let pythonKeywords: Set<String> = [
        "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def",
        "del", "elif", "else", "except", "False", "finally", "for", "from", "global", "if",
        "import", "in", "is", "lambda", "match", "None", "nonlocal", "not", "or", "pass",
        "raise", "return", "self", "cls", "True", "try", "while", "with", "yield",
    ]
    private nonisolated static let jsTsKeywords: Set<String> = [
        "abstract", "as", "async", "await", "break", "case", "catch", "class", "const",
        "continue", "debugger", "declare", "default", "delete", "do", "else", "enum", "export",
        "extends", "false", "finally", "for", "from", "function", "if", "implements", "import",
        "in", "instanceof", "interface", "keyof", "let", "module", "namespace", "new", "null",
        "of", "private", "protected", "public", "readonly", "return", "satisfies", "static",
        "super", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined",
        "var", "void", "while", "yield",
    ]
    private nonisolated static let cKeywords: Set<String> = [
        "auto", "break", "case", "const", "continue", "default", "do", "else", "enum",
        "extern", "for", "goto", "if", "inline", "NULL", "register", "restrict", "return",
        "sizeof", "static", "struct", "switch", "true", "false", "typedef", "union",
        "volatile", "while",
    ]
    private nonisolated static let cppKeywords: Set<String> = [
        "auto", "break", "case", "catch", "class", "co_await", "co_return", "co_yield",
        "concept", "const", "constexpr", "continue", "default", "delete", "do", "else", "enum",
        "explicit", "extern", "false", "final", "for", "friend", "if", "inline", "mutable",
        "namespace", "new", "noexcept", "nullptr", "operator", "override", "private",
        "protected", "public", "requires", "return", "sizeof", "static", "struct", "switch",
        "template", "this", "throw", "true", "try", "typedef", "typename", "union", "using",
        "virtual", "volatile", "while",
    ]
    private nonisolated static let goKeywords: Set<String> = [
        "break", "case", "chan", "const", "continue", "default", "defer", "else",
        "fallthrough", "false", "for", "func", "go", "goto", "if", "import", "interface",
        "map", "nil", "package", "range", "return", "select", "struct", "switch", "true",
        "type", "var",
    ]
    private nonisolated static let javaKeywords: Set<String> = [
        "abstract", "assert", "break", "case", "catch", "class", "continue", "default", "do",
        "else", "enum", "extends", "false", "final", "finally", "for", "fun", "if",
        "implements", "import", "in", "instanceof", "interface", "new", "null", "object",
        "override", "package", "private", "protected", "public", "record", "return", "sealed",
        "static", "super", "switch", "synchronized", "this", "throw", "throws", "true", "try",
        "val", "var", "void", "when", "while",
    ]
    private nonisolated static let swiftKeywords: Set<String> = [
        "actor", "as", "async", "await", "break", "case", "catch", "class", "continue",
        "default", "defer", "do", "else", "enum", "extension", "false", "fileprivate", "for",
        "func", "guard", "if", "import", "in", "init", "internal", "is", "let", "mutating",
        "nil", "open", "override", "private", "protocol", "public", "repeat", "return", "self",
        "Self", "some", "static", "struct", "super", "switch", "throw", "throws", "true",
        "try", "typealias", "var", "where", "while",
    ]
    private nonisolated static let shellKeywords: Set<String> = [
        "case", "do", "done", "elif", "else", "esac", "eval", "exec", "exit", "export",
        "false", "fi", "for", "function", "if", "in", "local", "readonly", "return", "set",
        "shift", "source", "then", "trap", "true", "unset", "until", "while",
    ]
    private nonisolated static let sqlKeywords: Set<String> = [
        "ADD", "ALL", "ALTER", "AND", "AS", "ASC", "BEGIN", "BETWEEN", "BY", "CASE", "COMMIT",
        "CREATE", "DEFAULT", "DELETE", "DESC", "DISTINCT", "DROP", "ELSE", "END", "EXISTS",
        "FALSE", "FOREIGN", "FROM", "GROUP", "HAVING", "IN", "INDEX", "INNER", "INSERT",
        "INTO", "IS", "JOIN", "KEY", "LEFT", "LIKE", "LIMIT", "NOT", "NULL", "OFFSET", "ON",
        "OR", "ORDER", "OUTER", "PRIMARY", "REFERENCES", "RETURNING", "RIGHT", "ROLLBACK",
        "SELECT", "SET", "TABLE", "THEN", "TRUE", "UNION", "UNIQUE", "UPDATE", "VALUES",
        "VIEW", "WHEN", "WHERE", "WITH",
    ]
    private nonisolated static let genericKeywords: Set<String> = [
        "async", "await", "break", "case", "class", "const", "continue", "def", "else", "enum",
        "export", "false", "False", "fn", "for", "from", "func", "function", "if", "import",
        "in", "let", "match", "nil", "none", "None", "null", "pub", "return", "struct",
        "switch", "true", "True", "type", "use", "var", "while",
    ]
    private nonisolated static let shellBuiltins: Set<String> = [
        "echo", "printf", "cd", "pwd", "test", "read", "grep", "sed", "awk", "find", "xargs",
        "curl", "git", "cargo", "nix", "python3", "mkdir", "rm", "cp", "mv", "ls", "cat",
        "chmod",
    ]

    private nonisolated static let rustTypes: Set<String> = [
        "bool", "char", "str", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32",
        "u64", "u128", "usize", "f32", "f64", "String", "Vec", "Option", "Result", "Box",
        "Rc", "Arc", "RefCell", "Cell", "HashMap", "HashSet",
    ]
    private nonisolated static let pythonTypes: Set<String> = [
        "str", "int", "float", "bool", "bytes", "list", "dict", "set", "tuple", "object",
        "Any", "Optional", "Union", "Sequence", "Mapping", "Callable",
    ]
    private nonisolated static let jsTsTypes: Set<String> = [
        "string", "number", "boolean", "bigint", "symbol", "any", "unknown", "never", "object",
        "Array", "Promise", "Record", "Map", "Set",
    ]
    private nonisolated static let cCppTypes: Set<String> = [
        "void", "bool", "char", "short", "int", "long", "float", "double", "signed",
        "unsigned", "size_t", "ssize_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t",
        "int8_t", "int16_t", "int32_t", "int64_t", "string", "vector",
    ]
    private nonisolated static let goTypes: Set<String> = [
        "bool", "byte", "error", "float32", "float64", "int", "int8", "int16", "int32",
        "int64", "rune", "string", "uint", "uint8", "uint16", "uint32", "uint64", "uintptr",
        "any",
    ]
    private nonisolated static let javaTypes: Set<String> = [
        "boolean", "byte", "char", "double", "float", "int", "long", "short", "String",
        "List", "Map", "Set", "Optional",
    ]
    private nonisolated static let swiftTypes: Set<String> = [
        "Bool", "Int", "UInt", "Float", "Double", "String", "Character", "Array",
        "Dictionary", "Set", "Optional", "Result", "Void", "Any",
    ]
    private nonisolated static let sqlTypes: Set<String> = [
        "INT", "INTEGER", "BIGINT", "SMALLINT", "TEXT", "VARCHAR", "CHAR", "BOOLEAN", "BOOL",
        "FLOAT", "DOUBLE", "REAL", "NUMERIC", "DECIMAL", "DATE", "TIMESTAMP", "JSON", "JSONB",
        "UUID", "BLOB",
    ]

    private nonisolated static func isKeyword(lang: CodeLanguage, word: String) -> Bool {
        switch lang {
        case .rust: return rustKeywords.contains(word)
        case .python: return pythonKeywords.contains(word)
        case .jsTs: return jsTsKeywords.contains(word)
        case .c: return cKeywords.contains(word)
        case .cpp: return cppKeywords.contains(word)
        case .go: return goKeywords.contains(word)
        case .java: return javaKeywords.contains(word)
        case .swift: return swiftKeywords.contains(word)
        case .shell: return shellKeywords.contains(word)
        case .json: return word == "true" || word == "false" || word == "null"
        case .toml: return word == "true" || word == "false"
        case .yaml: return word == "true" || word == "false" || word == "null" || word == "yes" || word == "no"
        case .sql: return sqlKeywords.contains(word.uppercased())
        case .generic: return genericKeywords.contains(word)
        case .html, .css: return false
        }
    }

    private nonisolated static func isBuiltinType(lang: CodeLanguage, word: String) -> Bool {
        switch lang {
        case .rust: return rustTypes.contains(word)
        case .python: return pythonTypes.contains(word)
        case .jsTs: return jsTsTypes.contains(word)
        case .c, .cpp: return cCppTypes.contains(word)
        case .go: return goTypes.contains(word)
        case .java: return javaTypes.contains(word)
        case .swift: return swiftTypes.contains(word)
        case .sql: return sqlTypes.contains(word.uppercased())
        default: return false
        }
    }
}
