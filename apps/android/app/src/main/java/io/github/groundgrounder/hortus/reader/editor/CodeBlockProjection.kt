// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.editor

import androidx.compose.ui.graphics.toArgb
import io.github.groundgrounder.hortus.reader.model.ReaderPalette
import io.github.groundgrounder.hortus.reader.ui.scanYamlFrontmatter
import io.github.groundgrounder.hortus.ui.HortusPaletteTokens

internal data class FrontmatterBlock(
    val openingLine: Int,
    val closingLine: Int,
    val fullRange: SourceRange,
    val contentRange: SourceRange,
    val propertyCount: Int,
) {
    val lines: IntRange get() = openingLine..closingLine
}

internal data class PrefixFenceState(
    val fenceChar: Char,
    val fenceLen: Int,
    val language: String?,
)

internal data class FencedCodeBlock(
    val openingLine: Int,
    val closingLine: Int?,
    val lastLine: Int,
    val fullRange: SourceRange,
    val contentRange: SourceRange,
    val language: String?,
    val languageRange: SourceRange?,
    val fenceMarkerRange: SourceRange,
    val trailingInfoRange: SourceRange?,
    val isContinuation: Boolean = false,
) {
    val lines: IntRange get() = openingLine..lastLine
    val isMermaid: Boolean get() = language == "mermaid"
}

internal data class CalloutBlock(
    val kind: String,
    val headerLine: Int,
    val lines: IntRange,
)

private val openingFenceRegex = Regex("""^([ \t]{0,3})(`{3,}|~{3,})([^\r\n]*)$""")
private val calloutHeaderRegex = Regex("""^[ \t]{0,3}>[ \t]*\[!([a-zA-Z-]+)\][+-]?[ \t]*""")
private val quotePrefixRegex = Regex("""^[ \t]{0,3}>""")

/**
 * 解析文档头部合法 YAML Frontmatter（`---` 至 `---` / `...`）并统计顶层属性数。
 * 规则与 Rust `body_start` 保持一致；未闭合或非首行开始时返回 null。
 */
internal fun parseFrontmatterBlock(text: String, projection: LivePreviewProjection): FrontmatterBlock? {
    if (!text.startsWith("---\n") && !text.startsWith("---\r\n")) return null
    val scan = scanYamlFrontmatter(
        lineCount = projection.lineCount,
        lineAt = { line ->
            val content = projection.lineContent(line)
            text.substring(content.start, content.end)
        },
        requireOpeningFence = true,
        requireClosingFence = true,
    ) ?: return null
    val start = projection.lineRange(0).start
    val fullEnd = projection.lineRange(scan.closingLine).end
    val bodyStart = projection.lineRange(1).start
    val bodyEnd = projection.lineRange(scan.closingLine).start
    return FrontmatterBlock(
        openingLine = scan.openingLine,
        closingLine = scan.closingLine,
        fullRange = SourceRange(start, fullEnd),
        contentRange = SourceRange(bodyStart, bodyEnd.coerceAtLeast(bodyStart)),
        propertyCount = scan.propertyCount,
    )
}

/**
 * 解析 Markdown 围栏代码块（跳过 Frontmatter 区域），保留语言标签范围供非激活态静默显示。
 * 若窗口起始落在未闭合围栏内，传入 [initialFence] 即可衔接高亮并在遇匹配闭合围栏时收口。
 */
internal fun parseFencedCodeBlocks(
    text: String,
    projection: LivePreviewProjection,
    frontmatter: FrontmatterBlock? = null,
    initialFence: PrefixFenceState? = null,
): List<FencedCodeBlock> = buildList {
    var line = (frontmatter?.closingLine ?: -1) + 1
    if (initialFence != null && frontmatter == null && line < projection.lineCount) {
        val fenceChar = initialFence.fenceChar
        val fenceLen = initialFence.fenceLen
        var closingLine: Int? = null
        var scan = line
        while (scan < projection.lineCount) {
            val scanContent = projection.lineContent(scan)
            val scanRaw = text.substring(scanContent.start, scanContent.end)
            val stripped = scanRaw.trimStart(' ', '\t')
            val leadingSpaces = scanRaw.length - stripped.length
            if (leadingSpaces <= 3 && stripped.length >= fenceLen) {
                var count = 0
                while (count < stripped.length && stripped[count] == fenceChar) count++
                if (count >= fenceLen && stripped.substring(count).all { it == ' ' || it == '\t' }) {
                    closingLine = scan
                    break
                }
            }
            scan++
        }
        val lastLine = closingLine ?: (projection.lineCount - 1)
        val bodyStart = projection.lineRange(line).start
        val bodyEnd = if (closingLine != null) projection.lineRange(closingLine).start else projection.lineRange(lastLine).end
        add(
            FencedCodeBlock(
                openingLine = line,
                closingLine = closingLine,
                lastLine = lastLine,
                fullRange = SourceRange(bodyStart, projection.lineRange(lastLine).end),
                contentRange = SourceRange(bodyStart, bodyEnd.coerceAtLeast(bodyStart)),
                language = initialFence.language,
                languageRange = null,
                fenceMarkerRange = SourceRange(bodyStart, bodyStart),
                trailingInfoRange = null,
                isContinuation = true,
            ),
        )
        line = lastLine + 1
    }
    while (line < projection.lineCount) {
        val content = projection.lineContent(line)
        val raw = text.substring(content.start, content.end)
        val match = openingFenceRegex.find(raw)
        if (match == null) {
            line++
            continue
        }
        val indent = match.groupValues[1]
        val fence = match.groupValues[2]
        val info = match.groupValues[3]
        // CommonMark: 反引号围栏的 info string 不能包含反引号。
        if (fence[0] == '`' && info.contains('`')) {
            line++
            continue
        }
        val fenceChar = fence[0]
        val fenceLen = fence.length
        var closingLine: Int? = null
        var scan = line + 1
        while (scan < projection.lineCount) {
            val scanContent = projection.lineContent(scan)
            val scanRaw = text.substring(scanContent.start, scanContent.end)
            val stripped = scanRaw.trimStart(' ', '\t')
            val leadingSpaces = scanRaw.length - stripped.length
            if (leadingSpaces <= 3 && stripped.length >= fenceLen) {
                var count = 0
                while (count < stripped.length && stripped[count] == fenceChar) count++
                if (count >= fenceLen && stripped.substring(count).all { it == ' ' || it == '\t' }) {
                    closingLine = scan
                    break
                }
            }
            scan++
        }
        val lastLine = closingLine ?: (projection.lineCount - 1)
        val infoOffset = indent.length + fence.length
        val trimmedStart = info.indexOfFirst { it != ' ' && it != '\t' }
        val language: String?
        val languageRange: SourceRange?
        val trailingInfoRange: SourceRange?
        if (trimmedStart >= 0) {
            var endIdx = trimmedStart
            while (endIdx < info.length && info[endIdx] != ' ' && info[endIdx] != '\t') endIdx++
            val langRaw = info.substring(trimmedStart, endIdx)
            language = langRaw.lowercase()
            val langStart = content.start + infoOffset + trimmedStart
            val langEnd = content.start + infoOffset + endIdx
            languageRange = SourceRange(langStart, langEnd)
            trailingInfoRange = if (langEnd < content.end) SourceRange(langEnd, content.end) else null
        } else {
            language = null
            languageRange = null
            trailingInfoRange = null
        }
        val fenceMarkerEnd = languageRange?.start ?: content.end
        val bodyStart = if (line + 1 <= lastLine) projection.lineRange(line + 1).start else content.end
        val bodyEnd = if (closingLine != null) projection.lineRange(closingLine).start else projection.lineRange(lastLine).end
        add(
            FencedCodeBlock(
                openingLine = line,
                closingLine = closingLine,
                lastLine = lastLine,
                fullRange = SourceRange(projection.lineRange(line).start, projection.lineRange(lastLine).end),
                contentRange = SourceRange(bodyStart, bodyEnd.coerceAtLeast(bodyStart)),
                language = language,
                languageRange = languageRange,
                fenceMarkerRange = SourceRange(content.start, fenceMarkerEnd),
                trailingInfoRange = trailingInfoRange,
            ),
        )
        line = lastLine + 1
    }
}

/**
 * 识别 Callout 块级范围：从首行 `> [!TYPE]` 向下连续覆盖同一引用块的所有行，
 * 遇到非引用行、空行或新的 Callout 首行即终止。
 */
internal fun parseCalloutBlocks(
    text: String,
    projection: LivePreviewProjection,
    frontmatter: FrontmatterBlock? = null,
    fencedBlocks: List<FencedCodeBlock> = emptyList(),
): List<CalloutBlock> = buildList {
    val codeLines = buildSet {
        for (block in fencedBlocks) {
            for (line in block.lines) add(line)
        }
    }
    val startLine = (frontmatter?.closingLine ?: -1) + 1
    var line = startLine
    while (line < projection.lineCount) {
        if (line in codeLines) {
            line++
            continue
        }
        val content = projection.lineContent(line)
        val raw = text.substring(content.start, content.end)
        val match = calloutHeaderRegex.find(raw)
        val runs = projection.lineRuns(line)
        val hasQuoteOrCallout = runs.isEmpty() ||
            runs.any { it.mask and (SourceMask.CALLOUT or SourceMask.QUOTE) != 0 }
        val inProtected = runs.any { it.mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE or SourceMask.FRONTMATTER) != 0 }
        if (match == null || !hasQuoteOrCallout || inProtected) {
            line++
            continue
        }
        val kind = match.groupValues[1].lowercase()
        var endLine = line
        var scan = line + 1
        while (scan < projection.lineCount && scan !in codeLines) {
            val nextContent = projection.lineContent(scan)
            val nextRaw = text.substring(nextContent.start, nextContent.end)
            if (calloutHeaderRegex.containsMatchIn(nextRaw)) break
            val nextRuns = projection.lineRuns(scan)
            val nextProtected = nextRuns.any {
                it.mask and (SourceMask.CODE_BLOCK or SourceMask.FENCED_CODE or SourceMask.FRONTMATTER) != 0
            }
            if (nextProtected) break
            val continuesQuote = quotePrefixRegex.containsMatchIn(nextRaw) ||
                nextRuns.any { it.mask and SourceMask.QUOTE != 0 }
            if (!continuesQuote) break
            endLine = scan
            scan++
        }
        add(CalloutBlock(kind = kind, headerLine = line, lines = line..endLine))
        line = endLine + 1
    }
}

internal fun syntaxTokenColor(token: PlainToken, palette: ReaderPalette): Int {
    val dark = palette.dark
    return when (token) {
        PlainToken.KEY, PlainToken.HEADER -> if (dark) HortusPaletteTokens.darkSyntaxKeyword.toArgb() else HortusPaletteTokens.lightSyntaxKeyword.toArgb()
        PlainToken.COMMENT, PlainToken.SEPARATOR -> if (dark) HortusPaletteTokens.darkSyntaxComment.toArgb() else HortusPaletteTokens.lightSyntaxComment.toArgb()
        PlainToken.KEYWORD -> if (dark) HortusPaletteTokens.darkSyntaxKeyword.toArgb() else HortusPaletteTokens.lightSyntaxKeyword.toArgb()
        PlainToken.TYPE -> if (dark) HortusPaletteTokens.darkSyntaxType.toArgb() else HortusPaletteTokens.lightSyntaxType.toArgb()
        PlainToken.STRING -> if (dark) HortusPaletteTokens.darkSyntaxString.toArgb() else HortusPaletteTokens.lightSyntaxString.toArgb()
        PlainToken.NUMBER -> if (dark) HortusPaletteTokens.darkSyntaxNumber.toArgb() else HortusPaletteTokens.lightSyntaxNumber.toArgb()
        PlainToken.LITERAL -> if (dark) HortusPaletteTokens.darkSyntaxLiteral.toArgb() else HortusPaletteTokens.lightSyntaxLiteral.toArgb()
    }
}
