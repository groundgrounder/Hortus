// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import io.github.groundgrounder.hortus.core.model.MASK_FRONTMATTER
import io.github.groundgrounder.hortus.core.model.TextItem

internal data class FrontmatterProperty(
    val key: String,
    val values: List<String>,
    val isList: Boolean = false,
)

internal fun TextItem.isFrontmatterBlock(): Boolean {
    if (text.isBlank()) return false
    if (runs.isEmpty()) return false
    return runs.all { (it.mask and MASK_FRONTMATTER) != 0 }
}

private val topLevelYamlKeyRegex = Regex("""^[^#\s:\-][^:\r\n]*:(?:[ \t]|$)""")

internal data class FrontmatterScan(
    val openingLine: Int,
    val closingLine: Int,
    val bodyStartLine: Int,
    val bodyEndLine: Int,
    val propertyCount: Int,
)

internal fun isTopLevelYamlKeyLine(line: String): Boolean {
    val first = line.firstOrNull() ?: return false
    return first != ' ' && first != '\t' && first != '#' && !line.startsWith("- ") &&
        topLevelYamlKeyRegex.containsMatchIn(line)
}

internal fun scanYamlFrontmatter(
    lineCount: Int,
    lineAt: (Int) -> String,
    requireOpeningFence: Boolean,
    requireClosingFence: Boolean,
): FrontmatterScan? {
    if (lineCount <= 0) return null
    val first = lineAt(0)
    val hasOpening = (if (requireOpeningFence) first.trimEnd(' ', '\t') else first.trim()) == "---"
    if (requireOpeningFence && !hasOpening) return null
    val bodyStart = if (hasOpening) 1 else 0
    var closing = -1
    var count = 0
    for (line in bodyStart until lineCount) {
        val raw = lineAt(line)
        val trimmed = raw.trimEnd(' ', '\t')
        if (hasOpening && (trimmed == "---" || trimmed == "...")) { closing = line; break }
        if (isTopLevelYamlKeyLine(raw)) count++
    }
    if (requireClosingFence && closing < 1) return null
    return FrontmatterScan(0, closing, bodyStart, if (closing >= 0) closing else lineCount, count)
}

/**
 * 从 YAML Frontmatter 原文或显示文本提取顶层属性项（键 + 单值/列表值），
 * 供阅读态圆角属性条与窄屏 `属性 · N 项` 折叠条复用。
 */
internal fun parseFrontmatterProperties(raw: String): List<FrontmatterProperty> {
    val lines = raw.lines()
    val scan = scanYamlFrontmatter(
        lineCount = lines.size,
        lineAt = lines::get,
        requireOpeningFence = false,
        requireClosingFence = false,
    ) ?: return emptyList()

    val properties = mutableListOf<FrontmatterProperty>()
    var currentKey: String? = null
    val currentValues = mutableListOf<String>()
    var currentIsList = false

    fun flush() {
        val key = currentKey ?: return
        properties += FrontmatterProperty(
            key = key,
            values = currentValues.toList(),
            isList = currentIsList,
        )
        currentKey = null
        currentValues.clear()
        currentIsList = false
    }

    for (i in scan.bodyStartLine until scan.bodyEndLine) {
        val line = lines[i]
        val trimmed = line.trim()
        if (trimmed.isEmpty() || trimmed.startsWith("#")) continue
        if (trimmed.startsWith("- ") && currentKey != null) {
            currentIsList = true
            val v = unquoteYamlValue(trimmed.removePrefix("- ").trim())
            if (v.isNotEmpty()) currentValues += v
            continue
        }
        if (!isTopLevelYamlKeyLine(line)) continue
        val colon = line.indexOf(':')
        if (colon <= 0) continue
        flush()
        val key = line.substring(0, colon).trim()
        if (key.isEmpty()) continue
        val rest = line.substring(colon + 1).trim()
        currentKey = key
        if (rest.startsWith("[") && rest.endsWith("]")) {
            currentIsList = true
            val inner = rest.substring(1, rest.length - 1).trim()
            if (inner.isNotEmpty()) {
                for (part in inner.split(',')) {
                    val v = unquoteYamlValue(part.trim())
                    if (v.isNotEmpty()) currentValues += v
                }
            }
        } else if (rest.isNotEmpty()) {
            currentValues += unquoteYamlValue(rest)
        }
    }
    flush()
    return properties
}

private fun unquoteYamlValue(value: String): String {
    if (value.length >= 2) {
        val first = value.first()
        val last = value.last()
        if ((first == '"' && last == '"') || (first == '\'' && last == '\'')) {
            return value.substring(1, value.length - 1)
        }
    }
    return value
}

internal fun extractFencedCodeMeta(engineText: String, item: TextItem): Pair<String?, String> {
    val start = item.sourceStart.coerceIn(0, engineText.length)
    val end = (item.sourceStart + item.sourceLength).coerceIn(start, engineText.length)
    val raw = engineText.substring(start, end)
    val lines = raw.lines()
    if (lines.isEmpty()) return null to item.text
    val open = lines.first().trimStart()
    val fenceChar = open.firstOrNull()
    if (fenceChar == '`' || fenceChar == '~') {
        var count = 0
        while (count < open.length && open[count] == fenceChar) count++
        if (count >= 3) {
            val info = open.substring(count).trim()
            val lang = info.takeWhile { it != ' ' && it != '\t' }.lowercase().ifEmpty { null }
            val bodyLines = lines.drop(1).toMutableList()
            while (bodyLines.isNotEmpty() && bodyLines.last().isBlank()) {
                bodyLines.removeAt(bodyLines.lastIndex)
            }
            if (bodyLines.isNotEmpty()) {
                val lastTrimmed = bodyLines.last().trim()
                if (lastTrimmed.length >= count && lastTrimmed.all { it == fenceChar }) {
                    bodyLines.removeAt(bodyLines.lastIndex)
                }
            }
            return lang to bodyLines.joinToString("\n")
        }
    }
    return null to item.text
}
