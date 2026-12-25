import AppKit
import HortusCore
import HortusApple

/// 表格列对齐方式，数值与 Rust `MediaBlock.alignments` 保持一致（0=左，1=中，2=右）。
enum TableColumnAlignment: UInt8, Equatable, Sendable {
    case left = 0
    case center = 1
    case right = 2

    var textAlignment: NSTextAlignment {
        switch self {
        case .left: .left
        case .center: .center
        case .right: .right
        }
    }
}

/// 表格单元格坐标（row == 0 为表头行，row >= 1 为数据行）。
struct TableCellCoord: Hashable, Sendable {
    var row: Int
    var column: Int
}

/// 表格结构与对齐操作。
enum TableAction: String, CaseIterable, Sendable {
    case insertRowAbove
    case insertRowBelow
    case deleteRow
    case insertColumnLeft
    case insertColumnRight
    case deleteColumn
    case alignLeft
    case alignCenter
    case alignRight
}

/// 纯原生 GFM 表格数据模型：与 Rust `crates/hortus-document/src/media.rs` 保持同口径解析、宽度计算与对齐写回。
struct TableModel: Equatable, Sendable {
    var prefix: String
    var lineEnding: String
    var hasTrailingNewline: Bool
    var alignments: [TableColumnAlignment]
    /// 第 0 行为表头行，第 1... 行为数据行；每行单元格数严格等于 `alignments.count`。
    var rows: [[String]]
    /// 每行超出表头列数的 GFM 尾部原始单元格，与 `rows` 一一对应；编辑可见单元格和序列化时原样保留。
    var trailingCells: [[String]]

    var columnCount: Int { alignments.count }
    var rowCount: Int { rows.count }

    init(
        prefix: String,
        lineEnding: String,
        hasTrailingNewline: Bool,
        alignments: [TableColumnAlignment],
        rows: [[String]],
        trailingCells: [[String]]? = nil
    ) {
        self.prefix = prefix
        self.lineEnding = lineEnding
        self.hasTrailingNewline = hasTrailingNewline
        self.alignments = alignments
        self.rows = rows
        if let trailingCells, trailingCells.count == rows.count {
            self.trailingCells = trailingCells
        } else {
            self.trailingCells = Array(repeating: [], count: rows.count)
        }
    }

    /// 复用 Rust `media.rs::source_width` 宽度口径：ASCII 计 1、组合音标计 0、CJK/全角等计 2。
    static func sourceWidth(_ text: String) -> Int {
        var total = 0
        for scalar in text.unicodeScalars {
            let value = scalar.value
            if value < 0x80 {
                total += 1
            } else if (0x0300...0x036F).contains(value) || (0xFE00...0xFE0F).contains(value) {
                total += 0
            } else {
                total += 2
            }
        }
        return total
    }

    /// 复用 Rust `media.rs::source_columns` 切分口径：去首尾管道符并按未转义 `|` 分列。
    static func sourceColumns(_ rawLine: String) -> [String] {
        var line = trimSpacesAndTabs(rawLine)
        if line.hasPrefix("|") {
            line.removeFirst()
        }
        if line.hasSuffix("|") {
            let prefixBeforePipe = line.dropLast()
            var trailingBackslashes = 0
            for scalar in prefixBeforePipe.unicodeScalars.reversed() {
                if scalar == "\\" { trailingBackslashes += 1 } else { break }
            }
            if trailingBackslashes % 2 == 0 {
                line.removeLast()
            }
        }
        var cells: [String] = []
        var current = ""
        var escaped = false
        for scalar in line.unicodeScalars {
            if scalar == "|" && !escaped {
                cells.append(trimSpacesAndTabs(current))
                current = ""
            } else {
                current.unicodeScalars.append(scalar)
            }
            escaped = (scalar == "\\") && !escaped
        }
        cells.append(trimSpacesAndTabs(current))
        return cells
    }

    /// 写回单元格前的安全转义：原始换行符替换为 `<br>`，未转义 `|` 统一转义为 `\|`（不重复转义已有 `\|`）。
    static func escapeCell(_ raw: String) -> String {
        // 先将各种换行序列统一替换为 <br>（按标量扫描避免 Swift 将 \r\n 视为单字符的问题）。
        var flat = ""
        let scalars = Array(raw.unicodeScalars)
        var i = 0
        while i < scalars.count {
            let scalar = scalars[i]
            if scalar == "\r" {
                flat.append("<br>")
                if i + 1 < scalars.count && scalars[i + 1] == "\n" {
                    i += 2
                } else {
                    i += 1
                }
            } else if scalar == "\n" {
                flat.append("<br>")
                i += 1
            } else {
                flat.unicodeScalars.append(scalar)
                i += 1
            }
        }
        let trimmed = trimSpacesAndTabs(flat)
        var output = ""
        var backslashes = 0
        for scalar in trimmed.unicodeScalars {
            if scalar == "\\" {
                backslashes += 1
                output.unicodeScalars.append(scalar)
            } else if scalar == "|" {
                if backslashes % 2 == 0 {
                    output.append("\\")
                }
                output.append("|")
                backslashes = 0
            } else {
                backslashes = 0
                output.unicodeScalars.append(scalar)
            }
        }
        return output
    }

    private static func trimSpacesAndTabs(_ text: String) -> String {
        let scalars = text.unicodeScalars
        var start = scalars.startIndex
        var end = scalars.endIndex
        while start < end && (scalars[start] == " " || scalars[start] == "\t") {
            start = scalars.index(after: start)
        }
        while end > start {
            let prev = scalars.index(before: end)
            if scalars[prev] == " " || scalars[prev] == "\t" {
                end = prev
            } else {
                break
            }
        }
        return String(scalars[start..<end])
    }

    private static func splitLines(_ text: String) -> (lines: [String], lineEnding: String, hasTrailingNewline: Bool) {
        let utf8 = Array(text.utf8)
        let hasCRLF = text.unicodeScalars.contains("\r")
        let lineEnding = hasCRLF ? "\r\n" : "\n"
        let hasTrailingNewline = utf8.last == 0x0A

        var lines: [String] = []
        var current: [Unicode.Scalar] = []
        let scalars = Array(text.unicodeScalars)
        var i = 0
        while i < scalars.count {
            let scalar = scalars[i]
            if scalar == "\r" {
                lines.append(String(String.UnicodeScalarView(current)))
                current.removeAll(keepingCapacity: true)
                if i + 1 < scalars.count && scalars[i + 1] == "\n" {
                    i += 2
                } else {
                    i += 1
                }
            } else if scalar == "\n" {
                lines.append(String(String.UnicodeScalarView(current)))
                current.removeAll(keepingCapacity: true)
                i += 1
            } else {
                current.append(scalar)
                i += 1
            }
        }
        if !current.isEmpty || !hasTrailingNewline {
            if !hasTrailingNewline {
                lines.append(String(String.UnicodeScalarView(current)))
            }
        }
        return (lines, lineEnding, hasTrailingNewline)
    }

    /// 按 `media.rs:495-514` 同口径将表格源码范围扩展至首行行首，完整保留公共缩进或引用前缀。
    static func fullSourceRange(in text: NSString, mediaRange: NSRange) -> (range: NSRange, prefix: String)? {
        guard mediaRange.location != NSNotFound,
              mediaRange.location >= 0,
              NSMaxRange(mediaRange) <= text.length,
              mediaRange.length > 0 else { return nil }
        var lineStart = mediaRange.location
        while lineStart > 0 && text.character(at: lineStart - 1) != 0x0A {
            lineStart -= 1
        }
        let prefix = text.substring(with: NSRange(location: lineStart, length: mediaRange.location - lineStart))
        guard prefix.unicodeScalars.allSatisfy({ $0 == " " || $0 == "\t" || $0 == ">" }) else {
            return nil
        }
        let fullRange = NSRange(location: lineStart, length: NSMaxRange(mediaRange) - lineStart)
        return (fullRange, prefix)
    }

    /// 从编辑态文本存储中定位并无损解析完整表格模型。
    static func locateAndParse(in text: NSString, mediaRange: NSRange) -> (fullRange: NSRange, model: TableModel)? {
        guard let located = fullSourceRange(in: text, mediaRange: mediaRange) else { return nil }
        let original = text.substring(with: located.range)
        guard let model = parse(original, prefix: located.prefix) else { return nil }
        return (located.range, model)
    }

    /// 解析整段表格 Markdown 源码（含前缀与原行尾）。
    static func parse(_ source: String, prefix: String = "") -> TableModel? {
        let (rawLines, lineEnding, hasTrailingNewline) = splitLines(source)
        guard rawLines.count >= 2 else { return nil }

        var parsedLines: [[String]] = []
        parsedLines.reserveCapacity(rawLines.count)
        for line in rawLines {
            let body: String
            if prefix.isEmpty {
                body = line
            } else if line.hasPrefix(prefix) {
                body = String(line.dropFirst(prefix.count))
            } else {
                let trimmedPrefix = trimSpacesAndTabs(prefix)
                if !trimmedPrefix.isEmpty && line.hasPrefix(trimmedPrefix) {
                    body = String(line.dropFirst(trimmedPrefix.count))
                } else {
                    return nil
                }
            }
            parsedLines.append(sourceColumns(body))
        }

        let headerCells = parsedLines[0]
        let delimiterCells = parsedLines[1]
        let columnCount = max(headerCells.count, delimiterCells.count)
        guard columnCount > 0 else { return nil }

        // 校验分隔行每格均符合 GFM 分隔符格式（仅含可选首尾 `:` 及至少一个 `-`）。
        var alignments: [TableColumnAlignment] = []
        alignments.reserveCapacity(columnCount)
        for col in 0..<columnCount {
            let raw = col < delimiterCells.count ? trimSpacesAndTabs(delimiterCells[col]) : "---"
            guard !raw.isEmpty else { return nil }
            let leftColon = raw.hasPrefix(":")
            let rightColon = raw.hasSuffix(":")
            var inner = Substring(raw)
            if leftColon { inner = inner.dropFirst() }
            if rightColon && !inner.isEmpty { inner = inner.dropLast() }
            guard !inner.isEmpty, inner.unicodeScalars.allSatisfy({ $0 == "-" }) else { return nil }
            if leftColon && rightColon {
                alignments.append(.center)
            } else if rightColon {
                alignments.append(.right)
            } else {
                alignments.append(.left)
            }
        }

        func splitRow(_ cells: [String]) -> (visible: [String], trailing: [String]) {
            if cells.count == columnCount { return (cells, []) }
            if cells.count > columnCount {
                return (Array(cells.prefix(columnCount)), Array(cells.dropFirst(columnCount)))
            }
            return (cells + Array(repeating: "", count: columnCount - cells.count), [])
        }

        let headerSplit = splitRow(headerCells)
        var rows: [[String]] = [headerSplit.visible]
        var trailingCells: [[String]] = [headerSplit.trailing]
        if parsedLines.count > 2 {
            for index in 2..<parsedLines.count {
                let split = splitRow(parsedLines[index])
                rows.append(split.visible)
                trailingCells.append(split.trailing)
            }
        }

        return TableModel(
            prefix: prefix,
            lineEnding: lineEnding,
            hasTrailingNewline: hasTrailingNewline,
            alignments: alignments,
            rows: rows,
            trailingCells: trailingCells
        )
    }

    /// 序列化为对齐整洁的 GFM 表格源码，列宽按 `sourceWidth` 计算且每列最小宽 3。
    func serialize() -> String {
        guard columnCount > 0, !rows.isEmpty else { return "" }
        var widths = Array(repeating: 3, count: columnCount)
        for row in rows {
            for column in 0..<columnCount {
                let cell = column < row.count ? row[column] : ""
                widths[column] = max(widths[column], Self.sourceWidth(cell))
            }
        }

        var lines: [String] = []
        lines.reserveCapacity(rows.count + 1)

        func formatDataRow(_ row: [String], trailing: [String]) -> String {
            var line = prefix
            line.append("|")
            for column in 0..<columnCount {
                let cell = column < row.count ? row[column] : ""
                let pad = max(0, widths[column] - Self.sourceWidth(cell))
                line.append(" ")
                line.append(cell)
                if pad > 0 { line.append(String(repeating: " ", count: pad)) }
                line.append(" |")
            }
            for extra in trailing {
                line.append(" ")
                line.append(extra)
                line.append(" |")
            }
            return line
        }

        func formatSeparatorRow() -> String {
            var line = prefix
            line.append("|")
            for column in 0..<columnCount {
                let width = widths[column]
                let align = alignments[column]
                line.append(" ")
                line.append(align == .center ? ":" : "-")
                line.append(String(repeating: "-", count: max(1, width - 2)))
                line.append(align != .left ? ":" : "-")
                line.append(" |")
            }
            return line
        }

        lines.append(formatDataRow(rows[0], trailing: trailingCells.indices.contains(0) ? trailingCells[0] : []))
        lines.append(formatSeparatorRow())
        if rows.count > 1 {
            for rowIndex in 1..<rows.count {
                let trailing = trailingCells.indices.contains(rowIndex) ? trailingCells[rowIndex] : []
                lines.append(formatDataRow(rows[rowIndex], trailing: trailing))
            }
        }

        var result = lines.joined(separator: lineEnding)
        if hasTrailingNewline {
            result.append(lineEnding)
        }
        return result
    }

    // MARK: - 边界守卫与单元格/结构编辑

    func canInsertRowAbove(row: Int) -> Bool {
        row > 0 && row < rows.count
    }

    func canInsertRowBelow(row: Int) -> Bool {
        row >= 0 && row < rows.count
    }

    func canDeleteRow(row: Int) -> Bool {
        row > 0 && row < rows.count
    }

    func canInsertColumnLeft(column: Int) -> Bool {
        column >= 0 && column < columnCount
    }

    func canInsertColumnRight(column: Int) -> Bool {
        column >= 0 && column < columnCount
    }

    func canDeleteColumn(column: Int) -> Bool {
        columnCount > 1 && column >= 0 && column < columnCount
    }

    func cellSource(at coord: TableCellCoord) -> String {
        guard coord.row >= 0, coord.row < rows.count,
              coord.column >= 0, coord.column < columnCount else { return "" }
        return rows[coord.row][coord.column]
    }

    func clamped(_ coord: TableCellCoord) -> TableCellCoord {
        TableCellCoord(
            row: min(max(0, coord.row), max(0, rowCount - 1)),
            column: min(max(0, coord.column), max(0, columnCount - 1))
        )
    }

    /// 更新指定单元格内容（自动执行安全转义）；若转义后与原内容一致，返回 `changed == false`。
    func updatingCell(at coord: TableCellCoord, rawValue: String) -> (model: TableModel, changed: Bool) {
        guard coord.row >= 0, coord.row < rows.count,
              coord.column >= 0, coord.column < columnCount else {
            return (self, false)
        }
        let escaped = Self.escapeCell(rawValue)
        if rows[coord.row][coord.column] == escaped {
            return (self, false)
        }
        var copy = self
        copy.rows[coord.row][coord.column] = escaped
        return (copy, true)
    }

    func insertingRowAbove(at coord: TableCellCoord) -> (model: TableModel, focus: TableCellCoord)? {
        guard canInsertRowAbove(row: coord.row) else { return nil }
        var copy = self
        copy.rows.insert(Array(repeating: "", count: columnCount), at: coord.row)
        copy.trailingCells.insert([], at: coord.row)
        return (copy, TableCellCoord(row: coord.row, column: min(coord.column, columnCount - 1)))
    }

    func insertingRowBelow(at coord: TableCellCoord, focusFirstColumn: Bool = false) -> (model: TableModel, focus: TableCellCoord)? {
        guard canInsertRowBelow(row: coord.row) else { return nil }
        var copy = self
        let targetRow = coord.row + 1
        copy.rows.insert(Array(repeating: "", count: columnCount), at: targetRow)
        copy.trailingCells.insert([], at: targetRow)
        let targetCol = focusFirstColumn ? 0 : min(max(0, coord.column), columnCount - 1)
        return (copy, TableCellCoord(row: targetRow, column: targetCol))
    }

    func deletingRow(at coord: TableCellCoord) -> (model: TableModel, focus: TableCellCoord)? {
        guard canDeleteRow(row: coord.row) else { return nil }
        var copy = self
        copy.rows.remove(at: coord.row)
        if copy.trailingCells.indices.contains(coord.row) {
            copy.trailingCells.remove(at: coord.row)
        }
        let targetRow = min(coord.row, copy.rows.count - 1)
        let targetCol = min(max(0, coord.column), columnCount - 1)
        return (copy, TableCellCoord(row: targetRow, column: targetCol))
    }

    func insertingColumnLeft(at coord: TableCellCoord) -> (model: TableModel, focus: TableCellCoord)? {
        guard canInsertColumnLeft(column: coord.column) else { return nil }
        var copy = self
        copy.alignments.insert(.left, at: coord.column)
        for r in copy.rows.indices {
            copy.rows[r].insert("", at: coord.column)
        }
        return (copy, TableCellCoord(row: min(max(0, coord.row), copy.rowCount - 1), column: coord.column))
    }

    func insertingColumnRight(at coord: TableCellCoord) -> (model: TableModel, focus: TableCellCoord)? {
        guard canInsertColumnRight(column: coord.column) else { return nil }
        var copy = self
        let targetCol = coord.column + 1
        copy.alignments.insert(.left, at: targetCol)
        for r in copy.rows.indices {
            copy.rows[r].insert("", at: targetCol)
        }
        return (copy, TableCellCoord(row: min(max(0, coord.row), copy.rowCount - 1), column: targetCol))
    }

    func deletingColumn(at coord: TableCellCoord) -> (model: TableModel, focus: TableCellCoord)? {
        guard canDeleteColumn(column: coord.column) else { return nil }
        var copy = self
        copy.alignments.remove(at: coord.column)
        for r in copy.rows.indices {
            copy.rows[r].remove(at: coord.column)
        }
        let targetCol = min(coord.column, copy.columnCount - 1)
        return (copy, TableCellCoord(row: min(max(0, coord.row), copy.rowCount - 1), column: targetCol))
    }

    func settingAlignment(_ alignment: TableColumnAlignment, forColumn column: Int) -> (model: TableModel, changed: Bool) {
        guard column >= 0, column < columnCount else { return (self, false) }
        if alignments[column] == alignment { return (self, false) }
        var copy = self
        copy.alignments[column] = alignment
        return (copy, true)
    }
}

// MARK: - 原生格内编辑器（NSTextView 子类）

/// 单元格原地编辑器：继承原生 NSTextView，保留完整系统输入法、撤销与文本选区能力。
@MainActor
final class TableCellEditorTextView: NSTextView {
    weak var hostTextView: DiagramTextView?
    let localUndoManager = UndoManager()
    override var undoManager: UndoManager? { localUndoManager }

    var onNavigateNext: (() -> Void)?
    var onNavigatePrevious: (() -> Void)?
    var onNavigateDownOrExit: (() -> Void)?
    var onNavigateUpOrExit: (() -> Void)?
    var onEscapeExit: (() -> Void)?
    var onLoseFocus: (() -> Void)?
    var onDraftChanged: (() -> Void)?
    var onRequestFindPanel: ((Any?) -> Void)?
    var onRequestAlignTable: (() -> Void)?
    var onBuildTableMenuItems: (() -> [NSMenuItem])?
    var onCompositionChange: ((Bool) -> Void)?
    var onSelectionChanged: (() -> Void)?
    var onFormatAction: ((MarkdownFormatAction) -> Bool)?

    var suppressResignNotification = false
    private var settingMarked = false
    var isComposing: Bool { settingMarked || hasMarkedText() }

    init() {
        let storage = NSTextStorage()
        let layout = NSLayoutManager()
        let container = NSTextContainer(size: CGSize(width: 200, height: CGFloat.greatestFiniteMagnitude))
        container.lineFragmentPadding = 0
        container.widthTracksTextView = true
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
        super.init(frame: .zero, textContainer: container)
        isEditable = true
        isSelectable = true
        isRichText = false
        allowsUndo = true
        drawsBackground = false
        isVerticallyResizable = false
        isHorizontallyResizable = false
        textContainerInset = NSSize(width: 10, height: 8)
        isAutomaticQuoteSubstitutionEnabled = false
        isAutomaticDashSubstitutionEnabled = false
        isAutomaticTextReplacementEnabled = false
        isAutomaticSpellingCorrectionEnabled = false
        isAutomaticTextCompletionEnabled = false
        isContinuousSpellCheckingEnabled = false
        usesFindBar = false
        usesAdaptiveColorMappingForDarkAppearance = true
        setAccessibilityIdentifier("table-cell-editor")
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private var bodyFontFamily: String?

    func configureStyle(fontSize: Double, bodyFont: String? = nil, isHeader: Bool, alignment: TableColumnAlignment) {
        self.bodyFontFamily = bodyFont
        let weight: NSFont.Weight = isHeader ? .bold : .regular
        let cellFont = AppFonts.bodyFont(family: bodyFont, size: fontSize, weight: weight)
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineSpacing = 4
        paragraph.alignment = alignment.textAlignment
        paragraph.lineBreakMode = .byWordWrapping
        let attrs: [NSAttributedString.Key: Any] = [
            .font: cellFont,
            .foregroundColor: NSColor.labelColor,
            .paragraphStyle: paragraph,
        ]
        font = cellFont
        textColor = .labelColor
        self.alignment = alignment.textAlignment
        defaultParagraphStyle = paragraph
        typingAttributes = attrs
        if let storage = textStorage, storage.length > 0 {
            storage.setAttributes(attrs, range: NSRange(location: 0, length: storage.length))
        }
    }

    func loadContent(_ value: String, selectAll: Bool) {
        localUndoManager.removeAllActions()
        string = value
        if let storage = textStorage, storage.length > 0 {
            storage.setAttributes(typingAttributes, range: NSRange(location: 0, length: storage.length))
        }
        let len = (value as NSString).length
        setSelectedRange(selectAll ? NSRange(location: 0, length: len) : NSRange(location: len, length: 0))
        localUndoManager.removeAllActions()
    }

    func requiredHeight(forCellWidth width: CGFloat) -> CGFloat {
        guard let layout = layoutManager, let container = textContainer else {
            return TableCanvas.minimumRowHeight(fontSize: Double(font?.pointSize ?? 15), bodyFont: bodyFontFamily)
        }
        let contentWidth = max(1, width - textContainerInset.width * 2)
        if abs(container.containerSize.width - contentWidth) > 0.25 {
            container.containerSize = CGSize(width: contentWidth, height: .greatestFiniteMagnitude)
        }
        layout.ensureLayout(for: container)
        let used = layout.usedRect(for: container).height
        let lineHeight = ceil((font?.ascender ?? 12) - (font?.descender ?? -3) + (font?.leading ?? 0))
        return ceil(max(used, lineHeight)) + textContainerInset.height * 2
    }

    func finishComposition(discardMarked: Bool = false) {
        let wasComposing = settingMarked || hasMarkedText()
        if hasMarkedText() {
            if discardMarked {
                let marked = markedRange()
                if marked.location != NSNotFound, marked.length > 0,
                   let storage = textStorage,
                   NSMaxRange(marked) <= storage.length {
                    storage.replaceCharacters(in: marked, with: "")
                    setSelectedRange(NSRange(location: min(marked.location, storage.length), length: 0))
                }
            }
            unmarkText()
            inputContext?.discardMarkedText()
        }
        if wasComposing {
            settingMarked = false
            onCompositionChange?(false)
        }
    }

    override func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        settingMarked = true
        onCompositionChange?(true)
        super.setMarkedText(string, selectedRange: selectedRange, replacementRange: replacementRange)
        settingMarked = false
        if !hasMarkedText() {
            onCompositionChange?(false)
        }
        onDraftChanged?()
        UndoMenuState.scheduleRefresh()
    }

    override func insertText(_ string: Any, replacementRange: NSRange) {
        let plain = (string as? NSAttributedString)?.string ?? string
        super.insertText(plain, replacementRange: replacementRange)
        if !hasMarkedText() {
            onCompositionChange?(false)
        }
        onDraftChanged?()
        UndoMenuState.scheduleRefresh()
    }

    override func unmarkText() {
        super.unmarkText()
        if !settingMarked {
            onCompositionChange?(false)
        }
        UndoMenuState.scheduleRefresh()
    }

    override func didChangeText() {
        super.didChangeText()
        onDraftChanged?()
        UndoMenuState.scheduleRefresh()
    }

    override func setSelectedRanges(_ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        onSelectionChanged?()
    }

    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted { hostTextView?.onPaneActivate?() }
        UndoMenuState.scheduleRefresh()
        return accepted
    }

    override func resignFirstResponder() -> Bool {
        if !suppressResignNotification {
            finishComposition()
        }
        let accepted = super.resignFirstResponder()
        if accepted && !suppressResignNotification {
            onLoseFocus?()
        }
        UndoMenuState.scheduleRefresh()
        return accepted
    }

    override func insertTab(_ sender: Any?) {
        guard !isComposing else { return }
        onNavigateNext?()
    }

    override func insertBacktab(_ sender: Any?) {
        guard !isComposing else { return }
        onNavigatePrevious?()
    }

    override func insertNewline(_ sender: Any?) {
        guard !isComposing else { return }
        let modifiers = NSApp.currentEvent?.modifierFlags.intersection(.deviceIndependentFlagsMask) ?? []
        if modifiers.contains(.option) || modifiers.contains(.shift) {
            insertText("<br>", replacementRange: selectedRange())
            return
        }
        onNavigateDownOrExit?()
    }

    override func insertNewlineIgnoringFieldEditor(_ sender: Any?) {
        guard !isComposing else { return }
        insertText("<br>", replacementRange: selectedRange())
    }

    override func insertLineBreak(_ sender: Any?) {
        guard !isComposing else { return }
        insertText("<br>", replacementRange: selectedRange())
    }

    override func cancelOperation(_ sender: Any?) {
        guard !isComposing else { return }
        onEscapeExit?()
    }

    override func moveUp(_ sender: Any?) {
        guard !isComposing else { return }
        if isCursorOnFirstVisualLine() {
            onNavigateUpOrExit?()
        } else {
            super.moveUp(sender)
        }
    }

    override func moveDown(_ sender: Any?) {
        guard !isComposing else { return }
        if isCursorOnLastVisualLine() {
            onNavigateDownOrExit?()
        } else {
            super.moveDown(sender)
        }
    }

    override func performFindPanelAction(_ sender: Any?) {
        guard !isComposing else { return }
        onRequestFindPanel?(sender)
    }

    @objc func alignTableSource(_ sender: Any?) {
        guard !isComposing else { return }
        onRequestAlignTable?()
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if !isComposing {
            let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            if mods == .command, event.charactersIgnoringModifiers == "/" {
                // 不吞掉 ⌘/ 源码模式快捷键，交由主菜单等效键处理。
                return false
            }
            if mods == [.shift, .option, .command],
               event.charactersIgnoringModifiers?.lowercased() == "t" {
                onRequestAlignTable?()
                return true
            }
            if mods == .command,
               window?.firstResponder === self,
               isEditable,
               let host = hostTextView, host.isEditable, !host.isReading, host.isMarkdownDocument,
               let key = event.charactersIgnoringModifiers?.lowercased() {
                if key == "b" {
                    _ = onFormatAction?(.bold)
                    return true
                }
                if key == "i" {
                    _ = onFormatAction?(.italic)
                    return true
                }
            }
        }
        return super.performKeyEquivalent(with: event)
    }

    override func paste(_ sender: Any?) {
        _ = readSelection(from: .general, type: .string)
    }

    override func pasteAsPlainText(_ sender: Any?) { paste(sender) }
    override func pasteAsRichText(_ sender: Any?) { paste(sender) }

    override func readSelection(from pboard: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        let plain = pboard.string(forType: .string) ?? pboard.data(forType: .rtf).flatMap {
            try? NSAttributedString(data: $0, options: [.documentType: NSAttributedString.DocumentType.rtf], documentAttributes: nil).string
        }
        guard isEditable, let text = plain else { return false }
        let normalized = text
            .replacingOccurrences(of: "\r\n", with: "<br>")
            .replacingOccurrences(of: "\r", with: "<br>")
            .replacingOccurrences(of: "\n", with: "<br>")
        insertText(normalized, replacementRange: selectedRange())
        return true
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let base = super.menu(for: event) ?? NSMenu()
        guard let items = onBuildTableMenuItems?(), !items.isEmpty else { return base }
        if !base.items.isEmpty { base.addItem(.separator()) }
        let submenuItem = NSMenuItem(title: L10n.string("Table"), action: nil, keyEquivalent: "")
        let submenu = NSMenu()
        submenu.autoenablesItems = false
        for item in items { submenu.addItem(item) }
        submenuItem.submenu = submenu
        base.addItem(submenuItem)
        return base
    }

    private func isCursorOnFirstVisualLine() -> Bool {
        let length = (string as NSString).length
        let sel = selectedRange()
        guard length > 0, sel.location > 0, let layout = layoutManager, let container = textContainer else {
            return true
        }
        layout.ensureLayout(for: container)
        let glyphCount = layout.numberOfGlyphs
        guard glyphCount > 0 else { return true }
        let firstRect = layout.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        let charIndex = min(sel.location, length - 1)
        let glyphIndex = min(layout.glyphIndexForCharacter(at: charIndex), glyphCount - 1)
        let currentRect = layout.lineFragmentUsedRect(forGlyphAt: glyphIndex, effectiveRange: nil)
        return abs(currentRect.minY - firstRect.minY) < 0.5
    }

    private func isCursorOnLastVisualLine() -> Bool {
        let length = (string as NSString).length
        let sel = selectedRange()
        let endLoc = NSMaxRange(sel)
        guard length > 0, endLoc < length, let layout = layoutManager, let container = textContainer else {
            return true
        }
        layout.ensureLayout(for: container)
        let glyphCount = layout.numberOfGlyphs
        guard glyphCount > 0 else { return true }
        let lastRect = layout.lineFragmentUsedRect(forGlyphAt: glyphCount - 1, effectiveRange: nil)
        let charIndex = min(endLoc, length - 1)
        let glyphIndex = min(layout.glyphIndexForCharacter(at: charIndex), glyphCount - 1)
        let currentRect = layout.lineFragmentUsedRect(forGlyphAt: glyphIndex, effectiveRange: nil)
        return abs(currentRect.maxY - lastRect.maxY) < 0.5
    }
}

// MARK: - 紧凑原生悬浮操作条

/// 表格格内编辑期间显示的紧凑原生悬浮操作条（浅/深双主题自适应，不抢焦点）。
@MainActor
final class TableActionBar: NSVisualEffectView {
    override var isFlipped: Bool { true }
    var onAction: ((TableAction) -> Void)?

    private final class BarButton: NSButton {
        let tableAction: TableAction
        var isSelectedState = false {
            didSet { if oldValue != isSelectedState { needsDisplay = true } }
        }
        private var hovering = false
        private var tracking: NSTrackingArea?

        init(action: TableAction, target: AnyObject?, selector: Selector) {
            self.tableAction = action
            super.init(frame: .zero)
            self.target = target
            self.action = selector
            isBordered = false
            bezelStyle = .inline
            setButtonType(.momentaryPushIn)
            refusesFirstResponder = true
            focusRingType = .none
            wantsLayer = true
            layer?.cornerRadius = 4
            setAccessibilityIdentifier("table-action-\(action.rawValue)")
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let tracking { removeTrackingArea(tracking) }
            let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow], owner: self)
            addTrackingArea(area)
            tracking = area
        }

        override func mouseEntered(with event: NSEvent) {
            hovering = true
            needsDisplay = true
        }

        override func mouseExited(with event: NSEvent) {
            hovering = false
            needsDisplay = true
        }

        override func draw(_ dirtyRect: NSRect) {
            if isSelectedState && isEnabled {
                NSColor.controlAccentColor.withAlphaComponent(0.16).setFill()
                NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 4, yRadius: 4).fill()
            } else if hovering && isEnabled {
                NSColor.labelColor.withAlphaComponent(0.08).setFill()
                NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 4, yRadius: 4).fill()
            }
            contentTintColor = !isEnabled
                ? NSColor.tertiaryLabelColor
                : (isSelectedState ? NSColor.controlAccentColor : NSColor.labelColor)
            super.draw(dirtyRect)
        }
    }

    private var buttons: [TableAction: BarButton] = [:]
    private var separators: [NSView] = []
    private(set) var barSize: CGSize = .zero

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        material = .popover
        blendingMode = .withinWindow
        state = .active
        wantsLayer = true
        layer?.cornerRadius = 6
        layer?.masksToBounds = false
        layer?.borderWidth = 0.5
        layer?.shadowOpacity = 0.14
        layer?.shadowRadius = 6
        layer?.shadowOffset = CGSize(width: 0, height: -2)
        setAccessibilityElement(false)
        setAccessibilityRole(.toolbar)
        setAccessibilityIdentifier("table-action-bar")
        buildControls()
        updateAppearanceColors()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateAppearanceColors()
    }

    private func updateAppearanceColors() {
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        layer?.borderColor = NSColor.separatorColor.withAlphaComponent(dark ? 0.55 : 0.70).cgColor
        layer?.shadowColor = NSColor.black.withAlphaComponent(dark ? 0.45 : 0.18).cgColor
        for sep in separators {
            sep.layer?.backgroundColor = NSColor.separatorColor.withAlphaComponent(dark ? 0.35 : 0.45).cgColor
        }
        buttons.values.forEach { $0.needsDisplay = true }
    }

    private func buildControls() {
        let specs: [(TableAction, NSImage?, String?, String)] = [
            (.insertRowAbove, Self.makeTableIcon(.insertRowAbove), nil, L10n.string("Insert Row Above")),
            (.insertRowBelow, Self.makeTableIcon(.insertRowBelow), nil, L10n.string("Insert Row Below")),
            (.deleteRow, Self.makeTableIcon(.deleteRow), nil, L10n.string("Delete Row")),
            (.insertColumnLeft, Self.makeTableIcon(.insertColumnLeft), nil, L10n.string("Insert Column Left")),
            (.insertColumnRight, Self.makeTableIcon(.insertColumnRight), nil, L10n.string("Insert Column Right")),
            (.deleteColumn, Self.makeTableIcon(.deleteColumn), nil, L10n.string("Delete Column")),
            (.alignLeft, NSImage(systemSymbolName: "text.alignleft", accessibilityDescription: L10n.string("Align Left")), nil, L10n.string("Align Left")),
            (.alignCenter, NSImage(systemSymbolName: "text.aligncenter", accessibilityDescription: L10n.string("Align Center")), nil, L10n.string("Align Center")),
            (.alignRight, NSImage(systemSymbolName: "text.alignright", accessibilityDescription: L10n.string("Align Right")), nil, L10n.string("Align Right")),
        ]

        let symbolConfig = NSImage.SymbolConfiguration(pointSize: 11, weight: .medium)
        let separatorAfter: Set<TableAction> = [.deleteRow, .deleteColumn]

        var x: CGFloat = 4
        let height: CGFloat = 22
        let buttonHeight: CGFloat = 18
        let buttonY: CGFloat = (height - buttonHeight) / 2

        for (action, image, title, tip) in specs {
            let button = BarButton(action: action, target: self, selector: #selector(handleButton(_:)))
            button.toolTip = tip
            button.setAccessibilityLabel(tip)
            let width: CGFloat
            if let title {
                button.title = title
                button.font = .systemFont(ofSize: 11, weight: .medium)
                button.imagePosition = .noImage
                let measured = (title as NSString).size(withAttributes: [.font: button.font!]).width
                width = ceil(measured) + 10
            } else {
                button.title = ""
                button.image = image?.withSymbolConfiguration(symbolConfig) ?? image
                button.image?.isTemplate = true
                button.imagePosition = .imageOnly
                button.imageScaling = .scaleProportionallyDown
                width = 21
            }
            button.frame = NSRect(x: x, y: buttonY, width: width, height: buttonHeight)
            addSubview(button)
            buttons[action] = button
            x += width + 2

            if separatorAfter.contains(action) {
                x += 2
                let sep = NSView(frame: NSRect(x: x, y: 5, width: 1, height: height - 10))
                sep.wantsLayer = true
                addSubview(sep)
                separators.append(sep)
                x += 5
            }
        }
        x += 2
        barSize = CGSize(width: x, height: height)
        frame.size = barSize
    }

    func update(model: TableModel, activeCell: TableCellCoord) {
        buttons[.insertRowAbove]?.isEnabled = model.canInsertRowAbove(row: activeCell.row)
        buttons[.insertRowBelow]?.isEnabled = model.canInsertRowBelow(row: activeCell.row)
        buttons[.deleteRow]?.isEnabled = model.canDeleteRow(row: activeCell.row)
        buttons[.insertColumnLeft]?.isEnabled = model.canInsertColumnLeft(column: activeCell.column)
        buttons[.insertColumnRight]?.isEnabled = model.canInsertColumnRight(column: activeCell.column)
        buttons[.deleteColumn]?.isEnabled = model.canDeleteColumn(column: activeCell.column)

        let alignment = activeCell.column < model.alignments.count ? model.alignments[activeCell.column] : .left
        buttons[.alignLeft]?.isSelectedState = alignment == .left
        buttons[.alignCenter]?.isSelectedState = alignment == .center
        buttons[.alignRight]?.isSelectedState = alignment == .right
        buttons.values.forEach { $0.needsDisplay = true }
    }

    func button(for action: TableAction) -> NSButton? {
        buttons[action]
    }

    @objc private func handleButton(_ sender: NSButton) {
        guard let button = sender as? BarButton, button.isEnabled else { return }
        onAction?(button.tableAction)
    }

    /// 用原生 Core Graphics 绘制 13x13 模板图标，清晰区分上/下插行、删行与左/右插列、删列。
    private static func makeTableIcon(_ action: TableAction) -> NSImage {
        let size = NSSize(width: 13, height: 13)
        let image = NSImage(size: size, flipped: true) { _ in
            NSColor.labelColor.setStroke()
            NSColor.labelColor.setFill()
            let stroke = { (path: NSBezierPath, width: CGFloat) in
                path.lineWidth = width
                path.lineCapStyle = .round
                path.lineJoinStyle = .round
                path.stroke()
            }
            func drawPlus(cx: CGFloat, cy: CGFloat, r: CGFloat = 2.3) {
                let p = NSBezierPath()
                p.move(to: CGPoint(x: cx - r, y: cy))
                p.line(to: CGPoint(x: cx + r, y: cy))
                p.move(to: CGPoint(x: cx, y: cy - r))
                p.line(to: CGPoint(x: cx, y: cy + r))
                stroke(p, 1.25)
            }
            func drawMinus(cx: CGFloat, cy: CGFloat, r: CGFloat = 2.4) {
                let p = NSBezierPath()
                p.move(to: CGPoint(x: cx - r, y: cy))
                p.line(to: CGPoint(x: cx + r, y: cy))
                stroke(p, 1.3)
            }

            switch action {
            case .insertRowAbove:
                drawPlus(cx: 6.5, cy: 3.0)
                let box = NSBezierPath(roundedRect: NSRect(x: 1.5, y: 7.2, width: 10, height: 4.3), xRadius: 1.2, yRadius: 1.2)
                stroke(box, 1.15)
            case .insertRowBelow:
                let box = NSBezierPath(roundedRect: NSRect(x: 1.5, y: 1.5, width: 10, height: 4.3), xRadius: 1.2, yRadius: 1.2)
                stroke(box, 1.15)
                drawPlus(cx: 6.5, cy: 10.0)
            case .deleteRow:
                let box = NSBezierPath(roundedRect: NSRect(x: 1.5, y: 3.6, width: 10, height: 5.8), xRadius: 1.3, yRadius: 1.3)
                stroke(box, 1.15)
                drawMinus(cx: 6.5, cy: 6.5)
            case .insertColumnLeft:
                drawPlus(cx: 3.0, cy: 6.5)
                let box = NSBezierPath(roundedRect: NSRect(x: 7.2, y: 1.5, width: 4.3, height: 10), xRadius: 1.2, yRadius: 1.2)
                stroke(box, 1.15)
            case .insertColumnRight:
                let box = NSBezierPath(roundedRect: NSRect(x: 1.5, y: 1.5, width: 4.3, height: 10), xRadius: 1.2, yRadius: 1.2)
                stroke(box, 1.15)
                drawPlus(cx: 10.0, cy: 6.5)
            case .deleteColumn:
                let box = NSBezierPath(roundedRect: NSRect(x: 3.6, y: 1.5, width: 5.8, height: 10), xRadius: 1.3, yRadius: 1.3)
                stroke(box, 1.15)
                drawMinus(cx: 6.5, cy: 6.5)
            default:
                break
            }
            return true
        }
        image.isTemplate = true
        return image
    }
}

// MARK: - 表格可视化格内编辑会话控制器

@MainActor
final class TableEditorController {
    struct Session {
        var fullRange: NSRange
        var mediaRange: NSRange
        var model: TableModel
        var activeCell: TableCellCoord
        weak var mediaView: MediaView?
    }

    weak var host: DiagramTextView?
    private(set) var session: Session?
    let cellEditor = TableCellEditorTextView()
    let actionBar = TableActionBar(frame: .zero)
    private(set) var isApplyingAtomicEdit = false
    private var isTransitioningCell = false

    var isActive: Bool { session != nil }
    var isComposing: Bool { isActive && cellEditor.isComposing }
    var activeMediaView: MediaView? { session?.mediaView }
    var activeProjectedRange: NSRange? { session?.mediaRange }
    /// 当前活动单元格是否存在尚未写回外层文档存储的草稿或组合态输入。
    var hasUncommittedDraft: Bool {
        guard let current = session else { return false }
        if cellEditor.isComposing { return true }
        let (_, changed) = current.model.updatingCell(at: current.activeCell, rawValue: cellEditor.string)
        return changed
    }

    init(host: DiagramTextView) {
        self.host = host
        cellEditor.hostTextView = host
        actionBar.isHidden = true

        cellEditor.onNavigateNext = { [weak self] in self?.navigateNext() }
        cellEditor.onNavigatePrevious = { [weak self] in self?.navigatePrevious() }
        cellEditor.onNavigateDownOrExit = { [weak self] in self?.navigateDownOrExit() }
        cellEditor.onNavigateUpOrExit = { [weak self] in self?.navigateUpOrExit() }
        cellEditor.onEscapeExit = { [weak self] in self?.escapeAndExit() }
        cellEditor.onLoseFocus = { [weak self] in self?.handleEditorLostFocus() }
        cellEditor.onDraftChanged = { [weak self] in self?.handleDraftChanged() }
        cellEditor.onRequestFindPanel = { [weak self] sender in self?.handleFindPanel(sender) }
        cellEditor.onRequestAlignTable = { [weak self] in self?.handleAlignTableShortcut() }
        cellEditor.onBuildTableMenuItems = { [weak self] in self?.buildActiveMenuItems() ?? [] }
        cellEditor.onCompositionChange = { [weak self] marked in
            self?.host?.onCompositionState?(marked)
        }
        cellEditor.onSelectionChanged = { [weak self] in
            self?.handleCellSelectionChanged()
        }
        cellEditor.onFormatAction = { [weak self] action in
            self?.applyInlineFormat(action) ?? false
        }
        actionBar.onAction = { [weak self] action in
            self?.performAction(action)
        }
    }

    // MARK: - 启动与切格

    func beginEditing(mediaView: MediaView, row: Int, column: Int, clickPointInCanvas: CGPoint? = nil) {
        guard let host, !host.isReading, host.isEditable, !host.hasMarkedText() else { return }
        guard let storage = host.textStorage,
              let index = host.mediaViews.firstIndex(where: { $0 === mediaView }),
              index < host.mediaBlocks.count else { return }

        // 已在同一张表格内编辑时，先结束组合再提交当前格，随后切换至目标格。
        if let existing = session, existing.mediaView === mediaView {
            let target = existing.model.clamped(TableCellCoord(row: row, column: column))
            if target == existing.activeCell {
                ensureCellEditorFocused()
                return
            }
            cellEditor.finishComposition(discardMarked: true)
            _ = commitCurrentCell()
            if var updated = session {
                let clamped = updated.model.clamped(TableCellCoord(row: row, column: column))
                updated.activeCell = clamped
                session = updated
                mountCellEditor(selectAll: false, clickPointInCanvas: clickPointInCanvas)
            }
            return
        }

        // 若正在编辑另一张表格，先提交并退出旧会话。
        if session != nil {
            endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
        }

        // 重新定位当前 mediaRange（提交旧表可能平移了后续块偏移）。
        guard let refreshedIndex = host.mediaViews.firstIndex(where: { $0 === mediaView }),
              refreshedIndex < host.mediaBlocks.count else { return }
        let currentMediaRange = host.mediaBlocks[refreshedIndex].range
        guard let parsed = TableModel.locateAndParse(in: storage.string as NSString, mediaRange: currentMediaRange) else {
            return
        }

        let clamped = parsed.model.clamped(TableCellCoord(row: row, column: column))
        session = Session(
            fullRange: parsed.fullRange,
            mediaRange: currentMediaRange,
            model: parsed.model,
            activeCell: clamped,
            mediaView: mediaView
        )
        host.editingCoordinator?.userDidInteract()
        mountCellEditor(selectAll: false, clickPointInCanvas: clickPointInCanvas)
    }

    private func mountCellEditor(selectAll: Bool, clickPointInCanvas: CGPoint? = nil) {
        guard let host, let current = session, let mediaView = current.mediaView,
              let canvas = mediaView.tableCanvas else { return }
        isTransitioningCell = true
        cellEditor.suppressResignNotification = true
        defer {
            cellEditor.suppressResignNotification = false
            isTransitioningCell = false
        }

        let cell = current.activeCell
        let align = cell.column < current.model.alignments.count ? current.model.alignments[cell.column] : .left
        let content = current.model.cellSource(at: cell)

        cellEditor.configureStyle(fontSize: host.bodyFontSize, bodyFont: host.bodyFontFamily, isHeader: cell.row == 0, alignment: align)
        cellEditor.loadContent(content, selectAll: selectAll)

        let colWidth = cell.column < canvas.columns.count ? canvas.columns[cell.column] : 0
        let baseHeight = canvas.baseRowHeight(at: cell.row)
        let neededHeight = colWidth > 0 ? cellEditor.requiredHeight(forCellWidth: colWidth) : baseHeight
        let targetMinHeight: CGFloat? = neededHeight > baseHeight + 0.5 ? neededHeight : nil
        canvas.setActiveEditingCell(cell, minimumRowHeight: targetMinHeight)
        mediaView.syncSizeFromTableCanvas(notifySizeChange: true)
        let finalRect = canvas.cellFrame(row: cell.row, column: cell.column)
        cellEditor.frame = finalRect
        if cellEditor.superview !== canvas {
            canvas.addSubview(cellEditor)
        }
        cellEditor.isHidden = false

        // 宽表横向滚动时自动将活动格滚入可视区。
        mediaView.scrollTableCellToVisible(finalRect)
        scrollCellIntoOuterViewport(mediaView: mediaView, cellRectInCanvas: finalRect, canvas: canvas)

        // 聚焦格内编辑器；若是单击进入，将光标落到点击位置附近。
        host.window?.makeFirstResponder(cellEditor)
        if let clickPointInCanvas {
            let local = cellEditor.convert(clickPointInCanvas, from: canvas)
            let charIndex = cellEditor.characterIndexForInsertion(at: local)
            let clamped = min(max(0, charIndex), (content as NSString).length)
            cellEditor.setSelectedRange(NSRange(location: clamped, length: 0))
        }

        // 以纯浮层更新并展示紧凑悬浮操作条，进出编辑不改变文档高度、不触发布局失效。
        if actionBar.superview !== host || host.subviews.last !== actionBar {
            host.addSubview(actionBar, positioned: .above, relativeTo: nil)
        }
        actionBar.update(model: current.model, activeCell: cell)
        actionBar.isHidden = false
        repositionActionBar()
        canvas.needsDisplay = true
        host.editingCoordinator?.scheduleFormatContextRefresh(immediate: true)
    }

    private func ensureCellEditorFocused() {
        guard let host, isActive else { return }
        if host.window?.firstResponder !== cellEditor {
            host.window?.makeFirstResponder(cellEditor)
        }
    }

    private func scrollCellIntoOuterViewport(mediaView: MediaView, cellRectInCanvas: NSRect, canvas: TableCanvas) {
        guard let host, let scroll = host.enclosingScrollView else { return }
        let rectInHost = host.convert(cellRectInCanvas, from: canvas)
        let visible = host.effectiveVisibleRect
        guard !rectInHost.isEmpty, visible.height > 1 else { return }
        // 活动格在垂直方向已完全可见时绝不触发外层滚动，避免无谓点亮滚动条。
        if rectInHost.minY >= visible.minY && rectInHost.maxY <= visible.maxY {
            return
        }
        let clip = scroll.contentView
        let minY = host.minScrollY
        let maxY = host.maxScrollY
        let desiredY: CGFloat
        if rectInHost.minY < visible.minY {
            desiredY = max(minY, rectInHost.minY - 8 - host.scrollTopInset)
        } else {
            desiredY = min(maxY, max(minY, rectInHost.maxY + 8 - visible.height - host.scrollTopInset))
        }
        if abs(clip.bounds.origin.y - desiredY) > 0.5 {
            clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: desiredY))
            scroll.reflectScrolledClipView(clip)
        }
    }

    /// 纯浮层定位紧凑悬浮操作条于表格顶部外沿右上角（不改变文档高度）；
    /// 当顶部放不下或贴近视口上沿时自动平滑改停表格底部外沿，避免遮挡表头/活动格或被裁切。
    func repositionActionBar() {
        guard let host, let mediaView = session?.mediaView, !actionBar.isHidden else { return }
        let barSize = actionBar.barSize
        let mediaFrame = mediaView.frame
        guard !mediaFrame.isEmpty else { return }
        let minX = max(8, host.textContainerInset.width)
        let maxX = max(minX, host.bounds.width - host.textContainerInset.width - barSize.width)
        let desiredX = min(maxX, max(minX, mediaFrame.maxX - barSize.width))
        let aboveY = mediaFrame.minY - barSize.height - 4
        let minVisibleTop = max(4, host.visibleRect.minY + 4)
        let desiredY: CGFloat
        if aboveY >= minVisibleTop {
            desiredY = aboveY
        } else {
            // 表格紧贴文档或视口顶端时平滑改停表格底部外沿，避免遮挡表头或被视口上沿裁切。
            desiredY = mediaFrame.maxY - 4
        }
        let nextFrame = NSRect(origin: CGPoint(x: floor(desiredX), y: floor(desiredY)), size: barSize)
        if actionBar.frame != nextFrame {
            actionBar.frame = nextFrame
        }
    }

    // MARK: - 原子写回与撤销支持

    enum CommitResult: Equatable {
        case unchanged
        case committed
        case rejected
    }

    @discardableResult
    func commitCurrentCellResult(actionName: String? = nil) -> CommitResult {
        guard let current = session else { return .unchanged }
        let draft = cellEditor.string
        let (updatedModel, changed) = current.model.updatingCell(at: current.activeCell, rawValue: draft)
        guard changed else { return .unchanged }
        let ok = applyModelChange(
            updatedModel,
            nextFocus: current.activeCell,
            actionName: actionName ?? L10n.string("Edit Cell"),
            remountEditor: false
        )
        if ok {
            cellEditor.localUndoManager.removeAllActions()
            return .committed
        }
        return .rejected
    }

    @discardableResult
    func commitCurrentCell(actionName: String? = nil) -> Bool {
        commitCurrentCellResult(actionName: actionName) == .committed
    }

    /// 供保存等外部路径在未处于 IME 组合态时先落盘当前未提交单元格草稿。
    func commitCurrentCellIfPossible() {
        guard isActive, !isComposing else { return }
        _ = commitCurrentCell()
    }

    /// 供切态与关闭前提交草稿并区分无变化、已提交与被宿主拒绝三种结果。
    @discardableResult
    func commitDraftForTransition(finishComposition: Bool = true) -> CommitResult {
        guard isActive else { return .unchanged }
        if cellEditor.isComposing {
            guard finishComposition else { return .rejected }
            cellEditor.finishComposition(discardMarked: true)
        }
        return commitCurrentCellResult()
    }

    /// 供关闭、退出、切态及外部热刷新前安全落入格内草稿；可选先结束并丢弃未确认 IME 组合输入。
    @discardableResult
    func commitDraftBeforePersistence(finishComposition: Bool = true) -> Bool {
        commitDraftForTransition(finishComposition: finishComposition) == .committed
    }

    private func applyModelChange(
        _ nextModel: TableModel,
        nextFocus: TableCellCoord,
        actionName: String,
        remountEditor: Bool,
        selectAllOnRemount: Bool = false
    ) -> Bool {
        guard let host, host.isEditable, let storage = host.textStorage, var current = session else {
            return false
        }
        guard current.fullRange.location >= 0, NSMaxRange(current.fullRange) <= storage.length else {
            return false
        }

        let replacement = nextModel.serialize()
        let oldRange = current.fullRange
        let oldString = (storage.string as NSString).substring(with: oldRange)
        guard replacement != oldString else {
            current.model = nextModel
            current.activeCell = nextModel.clamped(nextFocus)
            session = current
            if remountEditor { mountCellEditor(selectAll: selectAllOnRemount) }
            return false
        }

        let newLength = (replacement as NSString).length
        let prefixLength = (nextModel.prefix as NSString).length
        let newFullRange = NSRange(location: oldRange.location, length: newLength)
        let newMediaRange = NSRange(location: oldRange.location + prefixLength, length: max(0, newLength - prefixLength))

        // 先通过宿主校验后再更新 session 范围、模型与乐观画布；被拒绝时保留原模型与草稿防失步。
        isApplyingAtomicEdit = true
        cellEditor.suppressResignNotification = true
        let savedSelection = host.selectedRange()
        let savedOrigin = host.enclosingScrollView?.contentView.bounds.origin
        host.breakUndoCoalescing()
        guard host.shouldChangeText(in: oldRange, replacementString: replacement) else {
            host.breakUndoCoalescing()
            cellEditor.suppressResignNotification = false
            isApplyingAtomicEdit = false
            return false
        }

        current.model = nextModel
        current.fullRange = newFullRange
        current.mediaRange = newMediaRange
        current.activeCell = nextModel.clamped(nextFocus)
        session = current

        // 校验通过后再在内存画布上乐观更新结构/文本，确保 0 ms 无闪烁反馈。
        if let mediaView = current.mediaView {
            mediaView.applyOptimisticTable(model: nextModel, activeCell: current.activeCell, notifySizeChange: false)
        }

        storage.beginEditing()
        storage.replaceCharacters(in: oldRange, with: replacement)
        storage.endEditing()
        host.didChangeText()
        host.breakUndoCoalescing()
        host.undoManager?.setActionName(actionName)
        // 保持外层正文选区不落入表格内、随表后长度平移且在合法范围内。
        let delta = newLength - oldRange.length
        let adjustedLoc: Int
        if savedSelection.location >= NSMaxRange(oldRange) {
            adjustedLoc = savedSelection.location + delta
        } else if savedSelection.location > oldRange.location {
            adjustedLoc = oldRange.location
        } else {
            adjustedLoc = savedSelection.location
        }
        let clampedLoc = min(max(0, adjustedLoc), storage.length)
        let clampedLen = min(max(0, savedSelection.length), storage.length - clampedLoc)
        let safeSel = NSRange(location: clampedLoc, length: clampedLen)
        if host.selectedRange() != safeSel {
            host.setSelectedRange(safeSel)
        }
        // 原子写回期间钉住外层滚动位置（兼容顶部安全内边距），避免远端旧选区拽动视口或文首下跳。
        if let scroll = host.enclosingScrollView, let savedOrigin {
            let clip = scroll.contentView
            let targetY = min(host.maxScrollY, max(host.minScrollY, savedOrigin.y))
            if abs(clip.bounds.origin.y - targetY) > 0.5 || abs(clip.bounds.origin.x - savedOrigin.x) > 0.5 {
                clip.scroll(to: CGPoint(x: savedOrigin.x, y: targetY))
                scroll.reflectScrolledClipView(clip)
            }
        }
        cellEditor.suppressResignNotification = false
        isApplyingAtomicEdit = false

        if remountEditor {
            mountCellEditor(selectAll: selectAllOnRemount)
        } else {
            current.mediaView?.syncSizeFromTableCanvas(notifySizeChange: true)
            actionBar.update(model: nextModel, activeCell: current.activeCell)
            repositionActionBar()
        }
        UndoMenuState.scheduleRefresh()
        return true
    }

    // MARK: - 键盘导航

    private func navigateNext() {
        _ = commitCurrentCell()
        guard var current = session else { return }
        let row = current.activeCell.row
        let col = current.activeCell.column
        if col + 1 < current.model.columnCount {
            current.activeCell = TableCellCoord(row: row, column: col + 1)
            session = current
            mountCellEditor(selectAll: true)
        } else if row + 1 < current.model.rowCount {
            current.activeCell = TableCellCoord(row: row + 1, column: 0)
            session = current
            mountCellEditor(selectAll: true)
        } else if let added = current.model.insertingRowBelow(at: current.activeCell, focusFirstColumn: true) {
            // 末行末列按 Tab 自动在底部新增空数据行并立即聚焦新行首格。
            _ = applyModelChange(
                added.model,
                nextFocus: added.focus,
                actionName: L10n.string("Insert Row Below"),
                remountEditor: true,
                selectAllOnRemount: false
            )
        }
    }

    private func navigatePrevious() {
        _ = commitCurrentCell()
        guard var current = session else { return }
        let row = current.activeCell.row
        let col = current.activeCell.column
        if col > 0 {
            current.activeCell = TableCellCoord(row: row, column: col - 1)
            session = current
            mountCellEditor(selectAll: true)
        } else if row > 0 {
            current.activeCell = TableCellCoord(row: row - 1, column: current.model.columnCount - 1)
            session = current
            mountCellEditor(selectAll: true)
        } else {
            // (0, 0) 留在原地。
            ensureCellEditorFocused()
        }
    }

    private func navigateDownOrExit() {
        _ = commitCurrentCell()
        guard var current = session else { return }
        if current.activeCell.row + 1 < current.model.rowCount {
            current.activeCell = TableCellCoord(row: current.activeCell.row + 1, column: current.activeCell.column)
            session = current
            mountCellEditor(selectAll: true)
        } else {
            let after = caretOffsetAfterTable(current)
            endSession(commit: false, moveCaretTo: after, restoreFocus: true)
        }
    }

    private func navigateUpOrExit() {
        _ = commitCurrentCell()
        guard var current = session else { return }
        if current.activeCell.row > 0 {
            current.activeCell = TableCellCoord(row: current.activeCell.row - 1, column: current.activeCell.column)
            session = current
            mountCellEditor(selectAll: true)
        } else {
            let before = current.fullRange.location > 0 ? current.fullRange.location - 1 : 0
            endSession(commit: false, moveCaretTo: before, restoreFocus: true)
        }
    }

    private func escapeAndExit() {
        _ = commitCurrentCell()
        guard let current = session else { return }
        let after = caretOffsetAfterTable(current)
        endSession(commit: false, moveCaretTo: after, restoreFocus: true)
    }

    /// 计算退出表格后落到表后首行的安全光标偏移：跳过表格末行换行符，避免落入折叠表格内部。
    private func caretOffsetAfterTable(_ current: Session) -> Int {
        guard let storage = host?.textStorage else { return NSMaxRange(current.fullRange) }
        var after = NSMaxRange(current.fullRange)
        let text = storage.string as NSString
        if after < text.length && text.character(at: after) == 0x0A {
            after += 1
        }
        return min(after, text.length)
    }

    private func handleEditorLostFocus() {
        guard !isTransitioningCell, !isApplyingAtomicEdit, isActive else { return }
        endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
    }

    private func handleDraftChanged() {
        guard let current = session, let mediaView = current.mediaView, let canvas = mediaView.tableCanvas else { return }
        let cellRect = canvas.cellFrame(row: current.activeCell.row, column: current.activeCell.column)
        let neededHeight = cellEditor.requiredHeight(forCellWidth: cellRect.width)
        if neededHeight > cellRect.height + 0.5 {
            canvas.setActiveEditingCell(current.activeCell, minimumRowHeight: neededHeight)
            mediaView.syncSizeFromTableCanvas()
            cellEditor.frame = canvas.cellFrame(row: current.activeCell.row, column: current.activeCell.column)
            repositionActionBar()
        }
        host?.editingCoordinator?.scheduleFormatContextRefresh(immediate: false)
    }

    private func handleCellSelectionChanged() {
        guard isActive, !isTransitioningCell, !isApplyingAtomicEdit else { return }
        host?.editingCoordinator?.scheduleFormatContextRefresh(immediate: false)
    }

    /// 表格原位格内行内格式变换：仅放行 8 项行内格式，点击禁用块级项为安全空操作；
    /// 通过 `shouldChangeText` + `storage.replaceCharacters` + `didChangeText` 原位改写单元格草稿，
    /// 保留单步 `localUndoManager` 撤销与焦点不丢，绝不退出格内编辑或退回管道符源码。
    @discardableResult
    func applyInlineFormat(_ action: MarkdownFormatAction) -> Bool {
        guard isActive,
              let host,
              host.isEditable,
              !host.isReading,
              host.isMarkdownDocument,
              action.isInlineAction,
              cellEditor.isEditable,
              !cellEditor.isComposing,
              !cellEditor.hasMarkedText(),
              let storage = cellEditor.textStorage else {
            return false
        }
        if let doc = host.editingCoordinator?.document,
           doc.readOnlyReason != nil || doc.issue == .recovery || doc.knowledgeRenameLocked || doc.externalFormatLocked {
            return false
        }
        let text = storage.string
        let totalLength = storage.length
        let currentSelection = cellEditor.selectedRange()
        let selStart = min(max(0, currentSelection.location), totalLength)
        let selEnd = min(max(selStart, NSMaxRange(currentSelection)), totalLength)
        let edit = applyMarkdownFormat(
            text: text,
            selectionStart: UInt64(selStart),
            selectionEnd: UInt64(selEnd),
            action: action
        )
        guard edit.changed else {
            ensureCellEditorFocused()
            return false
        }
        let replaceStart = Int(edit.replaceStart)
        let replaceLength = Int(edit.replaceLength)
        guard replaceStart >= 0,
              replaceLength >= 0,
              replaceStart <= storage.length,
              replaceLength <= storage.length - replaceStart else {
            return false
        }
        let replaceRange = NSRange(location: replaceStart, length: replaceLength)
        let wasEmpty = storage.length == 0
        cellEditor.breakUndoCoalescing()
        var applied = false
        if cellEditor.shouldChangeText(in: replaceRange, replacementString: edit.replacement) {
            storage.beginEditing()
            storage.replaceCharacters(in: replaceRange, with: edit.replacement)
            if wasEmpty, storage.length > 0 {
                storage.setAttributes(cellEditor.typingAttributes, range: NSRange(location: 0, length: storage.length))
            }
            storage.endEditing()
            cellEditor.didChangeText()
            applied = true
        }
        cellEditor.breakUndoCoalescing()
        guard applied else { return false }
        cellEditor.localUndoManager.setActionName(action.localizedTitle)
        let newTotal = storage.length
        let newStart = min(max(0, Int(edit.selectionStart)), newTotal)
        let newEnd = min(max(newStart, Int(edit.selectionEnd)), newTotal)
        cellEditor.setSelectedRange(NSRange(location: newStart, length: newEnd - newStart))
        handleDraftChanged()
        ensureCellEditorFocused()
        host.editingCoordinator?.scheduleFormatContextRefresh(immediate: true)
        UndoMenuState.scheduleRefresh()
        return true
    }

    private func handleFindPanel(_ sender: Any?) {
        guard let host else { return }
        endSession(commit: true, moveCaretTo: nil, restoreFocus: true)
        host.performFindPanelAction(sender)
    }

    private func handleAlignTableShortcut() {
        guard let host, let current = session else { return }
        let target = current.mediaRange.location
        endSession(commit: true, moveCaretTo: target, restoreFocus: true)
        host.alignTableSource(nil)
    }

    // MARK: - 悬浮条与右键菜单动作

    func performAction(_ action: TableAction) {
        guard isActive else { return }
        cellEditor.finishComposition(discardMarked: true)
        _ = commitCurrentCell()
        guard let current = session else { return }
        let coord = current.activeCell
        switch action {
        case .insertRowAbove:
            if let result = current.model.insertingRowAbove(at: coord) {
                _ = applyModelChange(result.model, nextFocus: result.focus, actionName: L10n.string("Insert Row Above"), remountEditor: true)
            }
        case .insertRowBelow:
            if let result = current.model.insertingRowBelow(at: coord) {
                _ = applyModelChange(result.model, nextFocus: result.focus, actionName: L10n.string("Insert Row Below"), remountEditor: true)
            }
        case .deleteRow:
            if let result = current.model.deletingRow(at: coord) {
                _ = applyModelChange(result.model, nextFocus: result.focus, actionName: L10n.string("Delete Row"), remountEditor: true)
            }
        case .insertColumnLeft:
            if let result = current.model.insertingColumnLeft(at: coord) {
                _ = applyModelChange(result.model, nextFocus: result.focus, actionName: L10n.string("Insert Column Left"), remountEditor: true)
            }
        case .insertColumnRight:
            if let result = current.model.insertingColumnRight(at: coord) {
                _ = applyModelChange(result.model, nextFocus: result.focus, actionName: L10n.string("Insert Column Right"), remountEditor: true)
            }
        case .deleteColumn:
            if let result = current.model.deletingColumn(at: coord) {
                _ = applyModelChange(result.model, nextFocus: result.focus, actionName: L10n.string("Delete Column"), remountEditor: true)
            }
        case .alignLeft:
            let res = current.model.settingAlignment(.left, forColumn: coord.column)
            if res.changed {
                _ = applyModelChange(res.model, nextFocus: coord, actionName: L10n.string("Align Left"), remountEditor: true)
            }
        case .alignCenter:
            let res = current.model.settingAlignment(.center, forColumn: coord.column)
            if res.changed {
                _ = applyModelChange(res.model, nextFocus: coord, actionName: L10n.string("Align Center"), remountEditor: true)
            }
        case .alignRight:
            let res = current.model.settingAlignment(.right, forColumn: coord.column)
            if res.changed {
                _ = applyModelChange(res.model, nextFocus: coord, actionName: L10n.string("Align Right"), remountEditor: true)
            }
        }
    }

    /// 定位当前活动单元格在已提交表格 Markdown 源码中的精确 UTF-16 起点，供切入源码模式精准落位光标。
    func activeCellSourceLocation(in text: NSString) -> Int? {
        guard let current = session else { return nil }
        let fullEnd = min(NSMaxRange(current.fullRange), text.length)
        guard current.fullRange.location >= 0, current.fullRange.location < fullEnd else {
            return min(max(0, current.mediaRange.location), text.length)
        }
        let targetLineIndex = current.activeCell.row == 0 ? 0 : current.activeCell.row + 1
        var lineIndex = 0
        var offset = current.fullRange.location
        var lineRange = text.lineRange(for: NSRange(location: offset, length: 0))
        while lineIndex < targetLineIndex && NSMaxRange(lineRange) < fullEnd {
            offset = NSMaxRange(lineRange)
            lineRange = text.lineRange(for: NSRange(location: offset, length: 0))
            lineIndex += 1
        }
        let clampedEnd = min(NSMaxRange(lineRange), fullEnd)
        let prefixLen = (current.model.prefix as NSString).length
        var pos = min(lineRange.location + prefixLen, clampedEnd)
        var pipesSeen = 0
        let targetPipe = current.activeCell.column + 1
        var escaped = false
        while pos < clampedEnd {
            let unit = text.character(at: pos)
            if unit == 0x0A || unit == 0x0D { break }
            if unit == 0x7C && !escaped { // '|'
                pipesSeen += 1
                if pipesSeen == targetPipe {
                    var cellPos = pos + 1
                    if cellPos < clampedEnd && text.character(at: cellPos) == 0x20 {
                        cellPos += 1
                    }
                    return min(cellPos, text.length)
                }
            }
            escaped = (unit == 0x5C) && !escaped
            pos += 1
        }
        return min(max(0, current.mediaRange.location), text.length)
    }

    func makeContextMenu(for mediaView: MediaView, row: Int, column: Int) -> NSMenu? {
        guard let host, !host.isReading, host.isEditable, let storage = host.textStorage else { return nil }
        let model: TableModel
        let coord: TableCellCoord
        if let current = session, current.mediaView === mediaView {
            model = current.model
            coord = model.clamped(TableCellCoord(row: row, column: column))
        } else {
            guard let index = host.mediaViews.firstIndex(where: { $0 === mediaView }),
                  index < host.mediaBlocks.count,
                  let parsed = TableModel.locateAndParse(in: storage.string as NSString, mediaRange: host.mediaBlocks[index].range) else {
                return nil
            }
            model = parsed.model
            coord = model.clamped(TableCellCoord(row: row, column: column))
        }

        let menu = NSMenu()
        menu.autoenablesItems = false
        for item in buildMenuItems(model: model, coord: coord, mediaView: mediaView) {
            menu.addItem(item)
        }
        return menu
    }

    private func buildActiveMenuItems() -> [NSMenuItem] {
        guard let current = session, let mediaView = current.mediaView else { return [] }
        return buildMenuItems(model: current.model, coord: current.activeCell, mediaView: mediaView)
    }

    private final class MenuTargetPayload: NSObject {
        let action: TableAction
        weak var mediaView: MediaView?
        let coord: TableCellCoord
        init(action: TableAction, mediaView: MediaView, coord: TableCellCoord) {
            self.action = action
            self.mediaView = mediaView
            self.coord = coord
        }
    }

    private func buildMenuItems(model: TableModel, coord: TableCellCoord, mediaView: MediaView) -> [NSMenuItem] {
        let alignment = coord.column < model.alignments.count ? model.alignments[coord.column] : .left

        func makeItem(_ title: String, action: TableAction, enabled: Bool = true, checked: Bool = false) -> NSMenuItem {
            let item = NSMenuItem(title: title, action: #selector(handleContextMenuItem(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = MenuTargetPayload(action: action, mediaView: mediaView, coord: coord)
            item.isEnabled = enabled
            item.state = checked ? .on : .off
            return item
        }

        return [
            makeItem(L10n.string("Insert Row Above"), action: .insertRowAbove, enabled: model.canInsertRowAbove(row: coord.row)),
            makeItem(L10n.string("Insert Row Below"), action: .insertRowBelow, enabled: model.canInsertRowBelow(row: coord.row)),
            makeItem(L10n.string("Delete Row"), action: .deleteRow, enabled: model.canDeleteRow(row: coord.row)),
            .separator(),
            makeItem(L10n.string("Insert Column Left"), action: .insertColumnLeft, enabled: model.canInsertColumnLeft(column: coord.column)),
            makeItem(L10n.string("Insert Column Right"), action: .insertColumnRight, enabled: model.canInsertColumnRight(column: coord.column)),
            makeItem(L10n.string("Delete Column"), action: .deleteColumn, enabled: model.canDeleteColumn(column: coord.column)),
            .separator(),
            makeItem(L10n.string("Align Left"), action: .alignLeft, checked: alignment == .left),
            makeItem(L10n.string("Align Center"), action: .alignCenter, checked: alignment == .center),
            makeItem(L10n.string("Align Right"), action: .alignRight, checked: alignment == .right),
        ]
    }

    @objc private func handleContextMenuItem(_ sender: NSMenuItem) {
        guard let payload = sender.representedObject as? MenuTargetPayload,
              let mediaView = payload.mediaView else { return }
        beginEditing(mediaView: mediaView, row: payload.coord.row, column: payload.coord.column)
        performAction(payload.action)
    }

    // MARK: - 文本平移与后台异步刷新无缝承接

    /// 处理 `DiagramTextView.shiftBlocks`：
    /// - 自身原子写回：精确更新 `session.fullRange` / `session.mediaRange`，保持可视化投影零闪烁；
    /// - 外部撤销/重做命中活动表格：原地重解析模型并平滑同步草稿与焦点；
    /// - 编辑落在表格之前：平移范围。
    /// 返回需要保留在 `mediaBlocks`/`mediaViews` 中的活动表格新范围（若活动表格不受破坏）。
    func handleTextShift(original: NSRange, delta: Int, storage: NSString) -> (mediaView: MediaView, newMediaRange: NSRange)? {
        guard var current = session, let mediaView = current.mediaView else { return nil }
        if isApplyingAtomicEdit {
            return (mediaView, current.mediaRange)
        }

        let oldFull = current.fullRange
        if original.location >= NSMaxRange(oldFull) {
            return (mediaView, current.mediaRange)
        }
        if NSMaxRange(original) <= oldFull.location {
            current.fullRange.location += delta
            current.mediaRange.location += delta
            session = current
            return (mediaView, current.mediaRange)
        }

        // 编辑与当前活动表格相交（例如 ⌘Z / ⇧⌘Z 撤销重做）：尝试原地重解析并保活会话。
        let newFullLen = max(0, oldFull.length + delta)
        let candidateFull = NSRange(location: oldFull.location, length: newFullLen)
        if candidateFull.location >= 0, NSMaxRange(candidateFull) <= storage.length, candidateFull.length > 0 {
            let candidateText = storage.substring(with: candidateFull)
            if let reparsed = TableModel.parse(candidateText, prefix: current.model.prefix) {
                let prefixLen = (reparsed.prefix as NSString).length
                let newMediaRange = NSRange(location: candidateFull.location + prefixLen,
                                            length: max(0, candidateFull.length - prefixLen))
                current.fullRange = candidateFull
                current.mediaRange = newMediaRange
                current.model = reparsed
                current.activeCell = reparsed.clamped(current.activeCell)
                session = current

                let wasFocused = host?.window?.firstResponder === cellEditor
                isTransitioningCell = true
                cellEditor.suppressResignNotification = true
                cellEditor.finishComposition(discardMarked: true)
                mediaView.applyOptimisticTable(model: reparsed, activeCell: current.activeCell)
                cellEditor.loadContent(reparsed.cellSource(at: current.activeCell), selectAll: false)
                if let canvas = mediaView.tableCanvas {
                    let rect = canvas.cellFrame(row: current.activeCell.row, column: current.activeCell.column)
                    cellEditor.frame = rect
                    canvas.needsDisplay = true
                }
                actionBar.update(model: reparsed, activeCell: current.activeCell)
                repositionActionBar()
                cellEditor.suppressResignNotification = false
                isTransitioningCell = false
                if wasFocused { ensureCellEditorFocused() }
                host?.editingCoordinator?.scheduleFormatContextRefresh(immediate: true)
                return (mediaView, newMediaRange)
            }
        }

        // 撤销或外部编辑使表格不再合法：安全退出格内编辑。
        endSession(commit: false, moveCaretTo: nil, restoreFocus: true)
        return nil
    }

    /// 后台 `installMedia` 复用并原地更新活动表格后调用：无缝重锚几何，保留焦点、草稿与 IME 状态。
    /// 正文字体或字号热更新时，实时刷新当前激活的格内编辑器字体与行高。
    func refreshActiveCellStyle() {
        guard let current = session, let host, !cellEditor.isComposing else { return }
        let cell = current.activeCell
        let align = cell.column < current.model.alignments.count ? current.model.alignments[cell.column] : .left
        let savedSelection = cellEditor.selectedRange()
        cellEditor.configureStyle(fontSize: host.bodyFontSize, bodyFont: host.bodyFontFamily, isHeader: cell.row == 0, alignment: align)
        let len = (cellEditor.string as NSString).length
        let loc = min(savedSelection.location, len)
        cellEditor.setSelectedRange(NSRange(location: loc, length: min(savedSelection.length, len - loc)))
        if let mediaView = current.mediaView, let canvas = mediaView.tableCanvas {
            let colWidth = cell.column < canvas.columns.count ? canvas.columns[cell.column] : 0
            let baseHeight = canvas.baseRowHeight(at: cell.row)
            let neededHeight = colWidth > 0 ? cellEditor.requiredHeight(forCellWidth: colWidth) : baseHeight
            let targetMinHeight: CGFloat? = neededHeight > baseHeight + 0.5 ? neededHeight : nil
            canvas.setActiveEditingCell(cell, minimumRowHeight: targetMinHeight)
            mediaView.syncSizeFromTableCanvas(notifySizeChange: true)
            cellEditor.frame = canvas.cellFrame(row: cell.row, column: cell.column)
            repositionActionBar()
        }
    }

    func syncAfterMediaInstall(mediaRange: NSRange, mediaView: MediaView) {
        guard var current = session, let host, let storage = host.textStorage else { return }
        let wasFocused = host.window?.firstResponder === cellEditor
        current.mediaView = mediaView
        current.mediaRange = mediaRange
        if !cellEditor.isComposing {
            guard let parsed = TableModel.locateAndParse(in: storage.string as NSString, mediaRange: mediaRange) else {
                endSession(commit: false, moveCaretTo: nil, restoreFocus: false)
                return
            }
            current.fullRange = parsed.fullRange
            current.model = parsed.model
        } else if let located = TableModel.fullSourceRange(in: storage.string as NSString, mediaRange: mediaRange) {
            current.fullRange = located.range
        } else {
            endSession(commit: false, moveCaretTo: nil, restoreFocus: false)
            return
        }
        current.activeCell = current.model.clamped(current.activeCell)
        session = current

        guard let canvas = mediaView.tableCanvas else { return }
        isTransitioningCell = true
        cellEditor.suppressResignNotification = true
        defer {
            cellEditor.suppressResignNotification = false
            isTransitioningCell = false
        }

        let cell = current.activeCell
        let align = cell.column < current.model.alignments.count ? current.model.alignments[cell.column] : .left
        // 只同步排版几何与基础样式，不覆盖用户正在输入的草稿与 IME markedText。
        if !cellEditor.isComposing {
            let savedSelection = cellEditor.selectedRange()
            cellEditor.configureStyle(fontSize: host.bodyFontSize, bodyFont: host.bodyFontFamily, isHeader: cell.row == 0, alignment: align)
            let len = (cellEditor.string as NSString).length
            let loc = min(savedSelection.location, len)
            cellEditor.setSelectedRange(NSRange(location: loc, length: min(savedSelection.length, len - loc)))
        }
        let colWidth = cell.column < canvas.columns.count ? canvas.columns[cell.column] : 0
        let baseHeight = canvas.baseRowHeight(at: cell.row)
        let neededHeight = colWidth > 0 ? cellEditor.requiredHeight(forCellWidth: colWidth) : baseHeight
        let targetMinHeight: CGFloat? = neededHeight > baseHeight + 0.5 ? neededHeight : nil
        canvas.setActiveEditingCell(cell, minimumRowHeight: targetMinHeight)
        mediaView.syncSizeFromTableCanvas(notifySizeChange: false)
        let finalRect = canvas.cellFrame(row: cell.row, column: cell.column)
        cellEditor.frame = finalRect
        if cellEditor.superview !== canvas {
            canvas.addSubview(cellEditor)
        }
        cellEditor.isHidden = false
        mediaView.scrollTableCellToVisible(finalRect)
        if wasFocused && host.window?.firstResponder !== cellEditor {
            host.window?.makeFirstResponder(cellEditor)
        }
        actionBar.update(model: current.model, activeCell: cell)
        actionBar.isHidden = false
        repositionActionBar()
        canvas.needsDisplay = true
        host.editingCoordinator?.scheduleFormatContextRefresh(immediate: true)
    }

    // MARK: - 退出与清理

    func endSession(commit: Bool, moveCaretTo caret: Int?, restoreFocus: Bool) {
        guard let current = session else { return }
        if commit {
            if cellEditor.isComposing {
                cellEditor.finishComposition(discardMarked: true)
            }
            if commitCurrentCellResult() == .rejected {
                return
            }
        } else {
            cellEditor.finishComposition(discardMarked: true)
        }
        let mediaView = session?.mediaView ?? current.mediaView
        session = nil

        isTransitioningCell = true
        cellEditor.suppressResignNotification = true
        cellEditor.isHidden = true
        cellEditor.removeFromSuperview()
        cellEditor.localUndoManager.removeAllActions()
        actionBar.isHidden = true
        mediaView?.tableCanvas?.setActiveEditingCell(nil, minimumRowHeight: nil)
        mediaView?.syncSizeFromTableCanvas(notifySizeChange: true)
        cellEditor.suppressResignNotification = false
        isTransitioningCell = false

        guard let host else { return }
        let savedOrigin = host.enclosingScrollView?.contentView.bounds.origin
        if restoreFocus {
            host.window?.makeFirstResponder(host)
        }
        if let caret {
            let clamped = min(max(0, caret), host.sourceUTF16Length)
            host.setSelectedRange(NSRange(location: clamped, length: 0))
            host.editingCoordinator?.mediaSelectionChanged()
        } else {
            host.updateMediaProjection()
        }
        if let scroll = host.enclosingScrollView, let savedOrigin {
            let clip = scroll.contentView
            let targetY = min(host.maxScrollY, max(host.minScrollY, savedOrigin.y))
            if abs(clip.bounds.origin.y - targetY) > 0.5 || abs(clip.bounds.origin.x - savedOrigin.x) > 0.5 {
                clip.scroll(to: CGPoint(x: savedOrigin.x, y: targetY))
                scroll.reflectScrolledClipView(clip)
            }
        }
        UndoMenuState.scheduleRefresh()
        host.editingCoordinator?.scheduleFormatContextRefresh(immediate: true)
    }

    func tearDown() {
        session?.mediaView?.tableCanvas?.setActiveEditingCell(nil, minimumRowHeight: nil)
        session = nil
        cellEditor.suppressResignNotification = true
        cellEditor.finishComposition(discardMarked: true)
        cellEditor.isHidden = true
        cellEditor.removeFromSuperview()
        cellEditor.localUndoManager.removeAllActions()
        cellEditor.suppressResignNotification = false
        actionBar.isHidden = true
        actionBar.removeFromSuperview()
        host?.editingCoordinator?.scheduleFormatContextRefresh(immediate: true)
    }
}
