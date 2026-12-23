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

/**
 * 从 YAML Frontmatter 原文或显示文本提取顶层属性项（键 + 单值/列表值），
 * 供阅读态圆角属性条与窄屏 `属性 · N 项` 折叠条复用。
 */
internal fun parseFrontmatterProperties(raw: String): List<FrontmatterProperty> {
    val lines = raw.lines()
    if (lines.isEmpty()) return emptyList()
    val startIdx = if (lines.first().trim() == "---") 1 else 0
    val endIdx = if (startIdx == 1) {
        val close = lines.drop(1).indexOfFirst {
            val t = it.trim()
            t == "---" || t == "..."
        }
        if (close >= 0) close + 1 else lines.size
    } else lines.size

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

    for (i in startIdx until endIdx) {
        val line = lines[i]
        val trimmed = line.trim()
        if (trimmed.isEmpty() || trimmed.startsWith("#")) continue
        val isIndented = line.startsWith(" ") || line.startsWith("\t")
        if (trimmed.startsWith("- ") && currentKey != null) {
            currentIsList = true
            val v = unquoteYamlValue(trimmed.removePrefix("- ").trim())
            if (v.isNotEmpty()) currentValues += v
            continue
        }
        if (isIndented) continue
        val colon = line.indexOf(':')
        if (colon <= 0) continue
        flush()
        val key = line.substring(0, colon).trim()
        if (key.isEmpty() || key.startsWith("#")) continue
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
