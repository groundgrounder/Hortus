// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.app

internal enum class ReadableFile {
    MARKDOWN, MERMAID, PLAIN_TEXT;

    companion object {
        fun fromPath(path: String): ReadableFile? {
            val name = path.substringAfterLast('/')
            if (name.lastIndexOf('.') <= 0) return null
            return when (name.substringAfterLast('.').lowercase()) {
                "md", "markdown", "mkd", "mdown", "mkdn" -> MARKDOWN
                "mmd" -> MERMAID
                "txt", "yaml", "yml", "toml", "json", "csv", "tsv" -> PLAIN_TEXT
                else -> null
            }
        }
    }
}
