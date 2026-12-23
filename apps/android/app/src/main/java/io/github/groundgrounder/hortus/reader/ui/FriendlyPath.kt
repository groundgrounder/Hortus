// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

internal const val INTERNAL_STORAGE_PREFIX = "/storage/emulated/0"

/**
 * 将 `/storage/emulated/0/...` 格式化为面向用户的友好存储路径，
 * 非标准外部存储根或自定义路径则原样安全回退。
 */
internal fun formatFriendlyFolderPath(rawPath: String, internalStorageLabel: String): String {
    val trimmed = rawPath.trimEnd('/')
    if (trimmed == INTERNAL_STORAGE_PREFIX) return internalStorageLabel
    if (trimmed.startsWith("$INTERNAL_STORAGE_PREFIX/")) {
        val rest = trimmed.removePrefix("$INTERNAL_STORAGE_PREFIX/")
            .split('/')
            .filter { it.isNotEmpty() }
            .joinToString(" / ")
        return if (rest.isEmpty()) internalStorageLabel else "$internalStorageLabel / $rest"
    }
    return rawPath
}
