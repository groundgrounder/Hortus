// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.core.settings

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * 统一管理应用私有配置：
 * - 上次打开的库与笔记：`filesDir/config/reader-state.json`
 * - M2b 主题与字号设置：`filesDir/config/android-settings.json`
 * 构造阶段不做主线程磁盘 IO，所有文件读写均收敛至 IO 线程与原子替换。
 */
internal class AppSettingsRepository(context: Context) {
    private val directory = File(context.applicationContext.filesDir, "config")
    private val readerStateFile = File(directory, "reader-state.json")
    private val settingsFile = File(directory, "android-settings.json")
    private val ioLock = Any()

    private val _readerState = MutableStateFlow(ReaderPreferenceState(null, null))
    val readerState: StateFlow<ReaderPreferenceState> = _readerState.asStateFlow()

    private val _settings = MutableStateFlow(AppSettings())
    val settings: StateFlow<AppSettings> = _settings.asStateFlow()

    @Volatile
    private var preloaded = false

    val isPreloaded: Boolean get() = preloaded

    suspend fun preload() = withContext(Dispatchers.IO) {
        synchronized(ioLock) {
            if (preloaded) return@withContext
            _readerState.value = readReaderStateLocked()
            _settings.value = readSettingsLocked()
            preloaded = true
        }
    }

    fun currentReaderState(): ReaderPreferenceState = _readerState.value

    suspend fun loadReaderState(): ReaderPreferenceState = withContext(Dispatchers.IO) {
        synchronized(ioLock) {
            readReaderStateLocked().also {
                _readerState.value = it
                preloaded = true
            }
        }
    }

    suspend fun saveReaderState(vaultPath: String?, notePath: String?) = withContext(Dispatchers.IO) {
        synchronized(ioLock) {
            val previous = _readerState.value
            val recent = (listOfNotNull(vaultPath) + previous.recentFolders).distinct().take(12)
            val next = ReaderPreferenceState(
                vaultPath, notePath, recent,
                vaultPath?.takeIf { notePath != null } ?: previous.lastReadFolder,
                notePath ?: previous.lastReadFile,
            )
            _readerState.value = next
            preloaded = true
            writeJsonAtomically(
                readerStateFile,
                ".reader-state.tmp",
                JSONObject()
                    .put("vault", vaultPath ?: "")
                    .put("note", notePath ?: "")
                    .put("recentFolders", JSONArray(recent))
                    .put("lastReadFolder", next.lastReadFolder.orEmpty())
                    .put("lastReadFile", next.lastReadFile.orEmpty()).toString(2),
            )
        }
    }

    suspend fun setReaderFont(font: ReaderFont) = updateSettings { it.copy(readerFont = font) }

    suspend fun setReaderSpacing(spacing: ReaderSpacing) = updateSettings { it.copy(readerSpacing = spacing) }

    private suspend fun updateSettings(update: (AppSettings) -> AppSettings) = withContext(Dispatchers.IO) {
        preload()
        synchronized(ioLock) {
            val next = update(_settings.value)
            writeSettingsLocked(next)
            _settings.value = next
        }
    }

    suspend fun setThemeMode(mode: ThemeMode) = updateSettings { it.copy(themeMode = mode) }

    suspend fun setFontSizeSp(fontSizeSp: Float) = updateSettings {
        it.copy(fontSizeSp = fontSizeSp.coerceIn(MIN_READER_BODY_SP, MAX_READER_BODY_SP))
    }

    private fun readReaderStateLocked(): ReaderPreferenceState = try {
        if (!readerStateFile.isFile) {
            ReaderPreferenceState(null, null)
        } else {
            val json = JSONObject(readerStateFile.readText())
            val vault = json.optString("vault").takeIf { it.isNotBlank() }
            val recent = json.optJSONArray("recentFolders")
            val paths = List(recent?.length() ?: 0) { recent?.optString(it).orEmpty() }
                .filter(String::isNotBlank)
            val note = json.optString("note").takeIf { it.isNotBlank() }
            ReaderPreferenceState(
                vault, note, (listOfNotNull(vault) + paths).distinct().take(12),
                json.optString("lastReadFolder").takeIf(String::isNotBlank) ?: vault?.takeIf { note != null },
                json.optString("lastReadFile").takeIf(String::isNotBlank) ?: note,
            )
        }
    } catch (_: Exception) {
        ReaderPreferenceState(null, null)
    }

    private fun readSettingsLocked(): AppSettings = runCatching {
        AppSettings.fromJson(settingsFile.readText())
    }.getOrDefault(AppSettings())

    private fun writeSettingsLocked(value: AppSettings) {
        writeJsonAtomically(settingsFile, ".android-settings.tmp", value.toJson())
    }

    private fun writeJsonAtomically(target: File, tempName: String, json: String) {
        try {
            directory.mkdirs()
            val temporary = File(directory, tempName)
            temporary.writeText(json + "\n")
            Files.move(
                temporary.toPath(),
                target.toPath(),
                StandardCopyOption.REPLACE_EXISTING,
            )
        } catch (_: Exception) {
            Unit
        }
    }
}
