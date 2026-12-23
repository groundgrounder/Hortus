// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

/** GFM 表格列对齐方式，数值与 Rust `MediaBlock.alignments` 一致（0=左，1=中，2=右）。 */
internal enum class TableColumnAlignment(val code: UByte) {
    LEFT(0u),
    CENTER(1u),
    RIGHT(2u),
}

/** 表格单元格坐标（row == 0 为表头行，row >= 1 为数据行）。 */
internal data class TableCellCoord(
    val row: Int,
    val column: Int,
)

/**
 * 纯 Kotlin GFM 表格数据模型：与 Rust `crates/hortus-document/src/media.rs` 及桌面端
 * `TableEditor.swift` 保持同口径解析、宽度计算、转义、行列编辑与对齐序列化。
 */
internal data class TableModel(
    val prefix: String,
    val lineEnding: String,
    val hasTrailingNewline: Boolean,
    val alignments: List<TableColumnAlignment>,
    /** 第 0 行为表头行，第 1... 行为数据行；每行单元格数严格等于 `alignments.size`。 */
    val rows: List<List<String>>,
    /** 每行超出表头列数的 GFM 尾部原始单元格，与 `rows` 一一对应，序列化时原样保留。 */
    val trailingCells: List<List<String>> = List(rows.size) { emptyList() },
) {
    val columnCount: Int get() = alignments.size
    val rowCount: Int get() = rows.size

    fun canInsertRowAbove(row: Int): Boolean = row in 1 until rows.size
    fun canInsertRowBelow(row: Int): Boolean = row in rows.indices
    fun canDeleteRow(row: Int): Boolean = row in 1 until rows.size
    fun canInsertColumnLeft(column: Int): Boolean = column in 0 until columnCount
    fun canInsertColumnRight(column: Int): Boolean = column in 0 until columnCount
    fun canDeleteColumn(column: Int): Boolean = columnCount > 1 && column in 0 until columnCount

    fun cellSource(coord: TableCellCoord): String {
        if (coord.row !in rows.indices || coord.column !in 0 until columnCount) return ""
        return rows[coord.row][coord.column]
    }

    fun clamped(coord: TableCellCoord): TableCellCoord = TableCellCoord(
        row = coord.row.coerceIn(0, (rowCount - 1).coerceAtLeast(0)),
        column = coord.column.coerceIn(0, (columnCount - 1).coerceAtLeast(0)),
    )

    fun updatingCell(coord: TableCellCoord, rawValue: String): Pair<TableModel, Boolean> {
        if (coord.row !in rows.indices || coord.column !in 0 until columnCount) return this to false
        val escaped = escapeCell(rawValue)
        if (rows[coord.row][coord.column] == escaped) return this to false
        val nextRows = rows.mapIndexed { r, row ->
            if (r == coord.row) row.mapIndexed { c, cell -> if (c == coord.column) escaped else cell } else row
        }
        return copy(rows = nextRows) to true
    }

    fun insertingRowAbove(coord: TableCellCoord): Pair<TableModel, TableCellCoord>? {
        if (!canInsertRowAbove(coord.row)) return null
        val nextRows = rows.toMutableList().apply {
            add(coord.row, List(columnCount) { "" })
        }
        val nextTrailing = normalizedTrailing().toMutableList().apply {
            add(coord.row, emptyList())
        }
        val focus = TableCellCoord(coord.row, coord.column.coerceIn(0, columnCount - 1))
        return copy(rows = nextRows, trailingCells = nextTrailing) to focus
    }

    fun insertingRowBelow(
        coord: TableCellCoord,
        focusFirstColumn: Boolean = false,
    ): Pair<TableModel, TableCellCoord>? {
        if (!canInsertRowBelow(coord.row)) return null
        val targetRow = coord.row + 1
        val nextRows = rows.toMutableList().apply {
            add(targetRow, List(columnCount) { "" })
        }
        val nextTrailing = normalizedTrailing().toMutableList().apply {
            add(targetRow, emptyList())
        }
        val targetCol = if (focusFirstColumn) 0 else coord.column.coerceIn(0, columnCount - 1)
        return copy(rows = nextRows, trailingCells = nextTrailing) to TableCellCoord(targetRow, targetCol)
    }

    fun deletingRow(coord: TableCellCoord): Pair<TableModel, TableCellCoord>? {
        if (!canDeleteRow(coord.row)) return null
        val nextRows = rows.toMutableList().apply { removeAt(coord.row) }
        val nextTrailing = normalizedTrailing().toMutableList().apply { removeAt(coord.row) }
        val targetRow = coord.row.coerceAtMost(nextRows.lastIndex)
        val targetCol = coord.column.coerceIn(0, columnCount - 1)
        return copy(rows = nextRows, trailingCells = nextTrailing) to TableCellCoord(targetRow, targetCol)
    }

    fun insertingColumnLeft(coord: TableCellCoord): Pair<TableModel, TableCellCoord>? {
        if (!canInsertColumnLeft(coord.column)) return null
        val nextAlignments = alignments.toMutableList().apply { add(coord.column, TableColumnAlignment.LEFT) }
        val nextRows = rows.map { row ->
            row.toMutableList().apply { add(coord.column, "") }
        }
        val focus = TableCellCoord(coord.row.coerceIn(0, (rowCount - 1).coerceAtLeast(0)), coord.column)
        return copy(alignments = nextAlignments, rows = nextRows) to focus
    }

    fun insertingColumnRight(coord: TableCellCoord): Pair<TableModel, TableCellCoord>? {
        if (!canInsertColumnRight(coord.column)) return null
        val targetCol = coord.column + 1
        val nextAlignments = alignments.toMutableList().apply { add(targetCol, TableColumnAlignment.LEFT) }
        val nextRows = rows.map { row ->
            row.toMutableList().apply { add(targetCol, "") }
        }
        val focus = TableCellCoord(coord.row.coerceIn(0, (rowCount - 1).coerceAtLeast(0)), targetCol)
        return copy(alignments = nextAlignments, rows = nextRows) to focus
    }

    fun deletingColumn(coord: TableCellCoord): Pair<TableModel, TableCellCoord>? {
        if (!canDeleteColumn(coord.column)) return null
        val nextAlignments = alignments.toMutableList().apply { removeAt(coord.column) }
        val nextRows = rows.map { row ->
            row.toMutableList().apply { removeAt(coord.column) }
        }
        val targetCol = coord.column.coerceAtMost(nextAlignments.lastIndex)
        val focus = TableCellCoord(coord.row.coerceIn(0, (rowCount - 1).coerceAtLeast(0)), targetCol)
        return copy(alignments = nextAlignments, rows = nextRows) to focus
    }

    fun settingAlignment(alignment: TableColumnAlignment, column: Int): Pair<TableModel, Boolean> {
        if (column !in 0 until columnCount) return this to false
        if (alignments[column] == alignment) return this to false
        val nextAlignments = alignments.mapIndexed { idx, value -> if (idx == column) alignment else value }
        return copy(alignments = nextAlignments) to true
    }

    /** 序列化为对齐整洁的 GFM 表格源码，列宽按 `sourceWidth` 计算且每列最小宽 3。 */
    fun serialize(): String {
        if (columnCount <= 0 || rows.isEmpty()) return ""
        val widths = IntArray(columnCount) { 3 }
        for (row in rows) {
            for (col in 0 until columnCount) {
                val cell = row.getOrNull(col).orEmpty()
                val w = sourceWidth(cell)
                if (w > widths[col]) widths[col] = w
            }
        }
        val trailing = normalizedTrailing()
        val lines = ArrayList<String>(rows.size + 1)

        fun formatDataRow(rowIndex: Int): String = buildString {
            val row = rows[rowIndex]
            append(prefix)
            append('|')
            for (col in 0 until columnCount) {
                val cell = row.getOrNull(col).orEmpty()
                val pad = (widths[col] - sourceWidth(cell)).coerceAtLeast(0)
                append(' ')
                append(cell)
                repeat(pad) { append(' ') }
                append(" |")
            }
            for (extra in trailing[rowIndex]) {
                append(' ')
                append(extra)
                append(" |")
            }
        }

        fun formatSeparatorRow(): String = buildString {
            append(prefix)
            append('|')
            for (col in 0 until columnCount) {
                val width = widths[col]
                val align = alignments[col]
                append(' ')
                append(if (align == TableColumnAlignment.CENTER) ':' else '-')
                repeat((width - 2).coerceAtLeast(1)) { append('-') }
                append(if (align != TableColumnAlignment.LEFT) ':' else '-')
                append(" |")
            }
        }

        lines += formatDataRow(0)
        lines += formatSeparatorRow()
        for (rowIndex in 1 until rows.size) {
            lines += formatDataRow(rowIndex)
        }
        return buildString {
            lines.forEachIndexed { idx, line ->
                if (idx > 0) append(lineEnding)
                append(line)
            }
            if (hasTrailingNewline) append(lineEnding)
        }
    }

    private fun normalizedTrailing(): List<List<String>> =
        if (trailingCells.size == rows.size) trailingCells else List(rows.size) { idx -> trailingCells.getOrNull(idx).orEmpty() }

    companion object {
        private val tablePrefixRegex = Regex("""^[ \t>]*(?:\|[ \t]*)?$""")

        /** 复用 Rust `media.rs::source_width` 宽度口径：ASCII 计 1、组合音标计 0、CJK/全角等计 2。 */
        fun sourceWidth(text: String): Int {
            var total = 0
            var i = 0
            while (i < text.length) {
                val cp = text.codePointAt(i)
                i += Character.charCount(cp)
                total += when {
                    cp < 0x80 -> 1
                    cp in 0x0300..0x036F || cp in 0xFE00..0xFE0F -> 0
                    else -> 2
                }
            }
            return total
        }

        /** 复用 Rust `media.rs::source_columns` 切分口径：去首尾管道符并按未转义 `|` 分列。 */
        fun sourceColumns(rawLine: String): List<String> {
            var line = trimSpacesAndTabs(rawLine)
            if (line.startsWith('|')) {
                line = line.substring(1)
            }
            if (line.endsWith('|')) {
                var backslashes = 0
                var idx = line.length - 2
                while (idx >= 0 && line[idx] == '\\') {
                    backslashes++
                    idx--
                }
                if (backslashes % 2 == 0) {
                    line = line.substring(0, line.length - 1)
                }
            }
            val cells = mutableListOf<String>()
            val current = StringBuilder()
            var escaped = false
            for (ch in line) {
                if (ch == '|' && !escaped) {
                    cells += trimSpacesAndTabs(current.toString())
                    current.setLength(0)
                } else {
                    current.append(ch)
                }
                escaped = (ch == '\\') && !escaped
            }
            cells += trimSpacesAndTabs(current.toString())
            return cells
        }

        /** 写回单元格前的安全转义：原始换行符替换为 `<br>`，未转义 `|` 统一转义为 `\|`（不重复转义已有 `\|`）。 */
        fun escapeCell(raw: String): String {
            val flat = StringBuilder(raw.length)
            var i = 0
            while (i < raw.length) {
                val ch = raw[i]
                if (ch == '\r') {
                    flat.append("<br>")
                    i += if (i + 1 < raw.length && raw[i + 1] == '\n') 2 else 1
                } else if (ch == '\n') {
                    flat.append("<br>")
                    i++
                } else {
                    flat.append(ch)
                    i++
                }
            }
            val trimmed = trimSpacesAndTabs(flat.toString())
            val output = StringBuilder(trimmed.length)
            var backslashes = 0
            for (ch in trimmed) {
                when (ch) {
                    '\\' -> {
                        backslashes++
                        output.append(ch)
                    }
                    '|' -> {
                        if (backslashes % 2 == 0) output.append('\\')
                        output.append('|')
                        backslashes = 0
                    }
                    else -> {
                        backslashes = 0
                        output.append(ch)
                    }
                }
            }
            return output.toString()
        }

        /** 仅用于只读展示（如 Agent 回复表格）：将转义的 `\|` 还原为 `|`，`<br>` 转为换行。 */
        fun unescapeCellForDisplay(raw: String): String {
            val output = StringBuilder(raw.length)
            var i = 0
            while (i < raw.length) {
                if (raw[i] == '\\' && i + 1 < raw.length && raw[i + 1] == '|') {
                    output.append('|')
                    i += 2
                    continue
                }
                if (raw.regionMatches(i, "<br>", 0, 4, ignoreCase = true)) {
                    output.append('\n')
                    i += 4
                    continue
                }
                if (raw.regionMatches(i, "<br/>", 0, 5, ignoreCase = true)) {
                    output.append('\n')
                    i += 5
                    continue
                }
                if (raw.regionMatches(i, "<br />", 0, 6, ignoreCase = true)) {
                    output.append('\n')
                    i += 6
                    continue
                }
                output.append(raw[i])
                i++
            }
            return output.toString()
        }

        /** 校验并解析 GFM 分隔行各列对齐方式；任意一格不符合语法时返回 null。 */
        fun parseDelimiterAlignments(rawLine: String): List<TableColumnAlignment>? {
            val trimmed = trimSpacesAndTabs(rawLine)
            if (trimmed.isEmpty()) return null
            val cells = sourceColumns(trimmed)
            if (cells.isEmpty()) return null
            // 单列无管道的 `---` 会与 Setext 标题或水平分隔线混淆，要求包含 `|` 或多列。
            if (cells.size == 1 && !trimmed.contains('|')) return null
            val result = ArrayList<TableColumnAlignment>(cells.size)
            for (cell in cells) {
                val align = parseSingleDelimiter(cell) ?: return null
                result += align
            }
            return result
        }

        private fun parseSingleDelimiter(rawCell: String): TableColumnAlignment? {
            val raw = trimSpacesAndTabs(rawCell)
            if (raw.isEmpty()) return null
            val leftColon = raw.startsWith(':')
            val rightColon = raw.endsWith(':')
            val start = if (leftColon) 1 else 0
            val end = if (rightColon) raw.length - 1 else raw.length
            if (end <= start) return null
            for (i in start until end) {
                if (raw[i] != '-') return null
            }
            return when {
                leftColon && rightColon -> TableColumnAlignment.CENTER
                rightColon -> TableColumnAlignment.RIGHT
                else -> TableColumnAlignment.LEFT
            }
        }

        /** 从行首提取仅由空格、制表符与引用符号 `>` 构成的公共前缀。 */
        fun leadingPrefix(line: String): String {
            var end = 0
            while (end < line.length && (line[end] == ' ' || line[end] == '\t' || line[end] == '>')) {
                end++
            }
            return line.substring(0, end)
        }

        /**
         * 将 Rust `MediaBlock` 的表格源码范围回溯到首行行首（补回缩进/引用前缀及首个 `|`），
         * 并去除末尾换行符、吸纳末行行尾空白，确保第 2..N 行满足 `COLLAPSED_LINE` 零高塌缩。
         */
        fun previewRange(text: String, sourceStart: Int, sourceLength: Int): SourceRange? {
            if (sourceStart < 0 || sourceLength <= 0 || sourceStart + sourceLength > text.length) return null
            var lineStart = sourceStart
            while (lineStart > 0 && text[lineStart - 1] != '\n' && text[lineStart - 1] != '\r') {
                lineStart--
            }
            val gap = text.substring(lineStart, sourceStart)
            if (!tablePrefixRegex.matches(gap)) return null
            var end = sourceStart + sourceLength
            while (end > lineStart && (text[end - 1] == '\n' || text[end - 1] == '\r')) {
                end--
            }
            while (end < text.length && (text[end] == ' ' || text[end] == '\t')) {
                end++
            }
            return if (end > lineStart) SourceRange(lineStart, end) else null
        }

        /** 定位并无损解析位于给定范围内的完整 GFM 表格。 */
        fun locateAndParse(text: String, range: SourceRange): Pair<SourceRange, TableModel>? {
            if (range.start < 0 || range.end > text.length || range.length <= 0) return null
            var lineStart = range.start
            while (lineStart > 0 && text[lineStart - 1] != '\n' && text[lineStart - 1] != '\r') {
                lineStart--
            }
            val gap = text.substring(lineStart, range.start)
            if (!tablePrefixRegex.matches(gap)) return null
            var end = range.end
            while (end > lineStart && (text[end - 1] == '\n' || text[end - 1] == '\r')) {
                end--
            }
            val fullRange = SourceRange(lineStart, end)
            if (fullRange.length <= 0) return null
            val firstLineEnd = text.indexOfAny(charArrayOf('\n', '\r'), lineStart).let {
                if (it < 0 || it > end) end else it
            }
            val prefix = leadingPrefix(text.substring(lineStart, firstLineEnd))
            val slice = text.substring(fullRange.start, fullRange.end)
            val model = parse(slice, prefix) ?: return null
            return fullRange to model
        }

        /** 在光标所在位置探测并解析所属的 GFM 表格（用于格式栏表格按钮与新插表格打开）。 */
        fun findTableAtOffset(text: String, offset: Int): Pair<SourceRange, TableModel>? {
            if (text.isEmpty()) return null
            val projection = LivePreviewProjection(text, emptyList())
            val caretLine = projection.lineAt(offset.coerceIn(0, text.length))
            // 向上寻找连续非空且可能属于表格的起始行，避免扫完整篇文档。
            var blockStart = caretLine
            while (blockStart > 0) {
                val prevContent = projection.lineContent(blockStart - 1)
                val prev = text.substring(prevContent.start, prevContent.end)
                if (prev.isBlank() || !prev.contains('|')) break
                blockStart--
            }
            var line = blockStart
            while (line + 1 < projection.lineCount && line <= caretLine) {
                val headerContent = projection.lineContent(line)
                val headerRaw = text.substring(headerContent.start, headerContent.end)
                val prefix = leadingPrefix(headerRaw)
                val headerBody = stripPrefix(headerRaw, prefix)
                val delimContent = projection.lineContent(line + 1)
                val delimRaw = text.substring(delimContent.start, delimContent.end)
                val delimBody = stripPrefix(delimRaw, prefix)
                if (delimBody != null && headerBody != null && headerBody.contains('|')) {
                    val alignments = parseDelimiterAlignments(delimBody)
                    val headerCells = sourceColumns(headerBody)
                    if (alignments != null && alignments.size == headerCells.size) {
                        var lastLine = line + 1
                        while (lastLine + 1 < projection.lineCount) {
                            val nextContent = projection.lineContent(lastLine + 1)
                            val nextRaw = text.substring(nextContent.start, nextContent.end)
                            val nextBody = stripPrefix(nextRaw, prefix)
                            if (nextBody == null || nextBody.isBlank() || !nextBody.contains('|')) break
                            lastLine++
                        }
                        if (caretLine in line..lastLine) {
                            val tableRange = SourceRange(headerContent.start, projection.lineContent(lastLine).end)
                            val model = parse(text.substring(tableRange.start, tableRange.end), prefix)
                            if (model != null) return tableRange to model
                        }
                        line = lastLine + 1
                        continue
                    }
                }
                line++
            }
            return null
        }

        /** 解析整段表格 Markdown 源码（含公共前缀与原行尾）。 */
        fun parse(source: String, prefix: String = ""): TableModel? {
            val (rawLines, lineEnding, hasTrailingNewline) = splitLines(source)
            if (rawLines.size < 2) return null

            val parsedLines = ArrayList<List<String>>(rawLines.size)
            for (line in rawLines) {
                val body = stripPrefix(line, prefix) ?: return null
                parsedLines += sourceColumns(body)
            }

            val headerCells = parsedLines[0]
            val delimiterCells = parsedLines[1]
            val columnCount = maxOf(headerCells.size, delimiterCells.size)
            if (columnCount <= 0) return null

            val alignments = ArrayList<TableColumnAlignment>(columnCount)
            for (col in 0 until columnCount) {
                val raw = delimiterCells.getOrNull(col) ?: "---"
                val align = parseSingleDelimiter(raw) ?: return null
                alignments += align
            }

            fun splitRow(cells: List<String>): Pair<List<String>, List<String>> = when {
                cells.size == columnCount -> cells to emptyList()
                cells.size > columnCount -> cells.subList(0, columnCount).toList() to cells.subList(columnCount, cells.size).toList()
                else -> (cells + List(columnCount - cells.size) { "" }) to emptyList()
            }

            val rows = ArrayList<List<String>>(parsedLines.size - 1)
            val trailingCells = ArrayList<List<String>>(parsedLines.size - 1)
            val headerSplit = splitRow(headerCells)
            rows += headerSplit.first
            trailingCells += headerSplit.second
            for (index in 2 until parsedLines.size) {
                val split = splitRow(parsedLines[index])
                rows += split.first
                trailingCells += split.second
            }

            return TableModel(
                prefix = prefix,
                lineEnding = lineEnding,
                hasTrailingNewline = hasTrailingNewline,
                alignments = alignments,
                rows = rows,
                trailingCells = trailingCells,
            )
        }

        private fun stripPrefix(line: String, prefix: String): String? {
            if (prefix.isEmpty()) return line
            if (line.startsWith(prefix)) return line.substring(prefix.length)
            val trimmed = trimSpacesAndTabs(prefix)
            return if (trimmed.isNotEmpty() && line.startsWith(trimmed)) line.substring(trimmed.length) else null
        }

        private fun trimSpacesAndTabs(text: String): String {
            var start = 0
            var end = text.length
            while (start < end && (text[start] == ' ' || text[start] == '\t')) start++
            while (end > start && (text[end - 1] == ' ' || text[end - 1] == '\t')) end--
            return text.substring(start, end)
        }

        private data class SplitLinesResult(
            val lines: List<String>,
            val lineEnding: String,
            val hasTrailingNewline: Boolean,
        )

        private fun splitLines(text: String): SplitLinesResult {
            val lineEnding = if (text.contains('\r')) "\r\n" else "\n"
            val hasTrailingNewline = text.endsWith('\n')
            val lines = mutableListOf<String>()
            val current = StringBuilder()
            var i = 0
            while (i < text.length) {
                val ch = text[i]
                if (ch == '\r') {
                    lines += current.toString()
                    current.setLength(0)
                    i += if (i + 1 < text.length && text[i + 1] == '\n') 2 else 1
                } else if (ch == '\n') {
                    lines += current.toString()
                    current.setLength(0)
                    i++
                } else {
                    current.append(ch)
                    i++
                }
            }
            if (!hasTrailingNewline) {
                lines += current.toString()
            }
            return SplitLinesResult(lines, lineEnding, hasTrailingNewline)
        }
    }
}
