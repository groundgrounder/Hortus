// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.core.settings

internal const val DEFAULT_READER_BODY_SP = 17f
internal const val MIN_READER_BODY_SP = 12f
internal const val MAX_READER_BODY_SP = 28f

internal enum class ThemeMode(val serialized: String) {
    SYSTEM("system"),
    LIGHT("light"),
    DARK("dark");

    companion object {
        fun fromSerialized(value: String?): ThemeMode =
            entries.firstOrNull { it.serialized.equals(value, ignoreCase = true) } ?: SYSTEM
    }
}

internal enum class ReaderFont { SANS, SERIF, MONO }
internal enum class ReaderSpacing(val multiplier: Float) {
    COMPACT(1.52f), COMFORTABLE(1.72f), RELAXED(1.95f)
}

internal data class AppSettings(
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val fontSizeSp: Float = DEFAULT_READER_BODY_SP,
    val readerFont: ReaderFont = ReaderFont.SANS,
    val readerSpacing: ReaderSpacing = ReaderSpacing.COMFORTABLE,
) {
    fun toJson(): String = ConfigJson.write(
        linkedMapOf(
            "themeMode" to themeMode.serialized,
            "fontSizeSp" to fontSizeSp,
            "readerFont" to readerFont.name,
            "readerSpacing" to readerSpacing.name,
        ),
    )

    companion object {
        fun fromJson(source: String): AppSettings = runCatching {
            val json = ConfigJson.read(source)
            val rawSize = json["fontSizeSp"]?.toString()?.toFloatOrNull()
            AppSettings(
                themeMode = ThemeMode.fromSerialized(json["themeMode"] as? String),
                fontSizeSp = rawSize?.takeIf(Float::isFinite)
                    ?.coerceIn(MIN_READER_BODY_SP, MAX_READER_BODY_SP) ?: DEFAULT_READER_BODY_SP,
                readerFont = ReaderFont.entries.firstOrNull { it.name == json["readerFont"] } ?: ReaderFont.SANS,
                readerSpacing = ReaderSpacing.entries.firstOrNull { it.name == json["readerSpacing"] }
                    ?: ReaderSpacing.COMFORTABLE,
            )
        }.getOrDefault(AppSettings())
    }
}

internal data class ReaderPreferenceState(
    val vaultPath: String?,
    val notePath: String?,
    val recentFolders: List<String> = emptyList(),
    val lastReadFolder: String? = vaultPath?.takeIf { notePath != null },
    val lastReadFile: String? = notePath,
)
