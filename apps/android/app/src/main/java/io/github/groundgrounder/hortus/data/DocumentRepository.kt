// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.data

import android.content.Context
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.app.ReadableFile
import io.github.groundgrounder.hortus.core.DocumentIssue
import io.github.groundgrounder.hortus.core.DocumentSession
import io.github.groundgrounder.hortus.core.DocumentUpdate
import io.github.groundgrounder.hortus.core.FileKind
import io.github.groundgrounder.hortus.core.KnowledgeMarkupInfo
import io.github.groundgrounder.hortus.core.ReadingModel
import io.github.groundgrounder.hortus.core.SaveChoice
import io.github.groundgrounder.hortus.core.diagramBlocks
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.OutlineRow
import io.github.groundgrounder.hortus.core.model.ReadingModelDecoder
import io.github.groundgrounder.hortus.core.model.buildReaderItems
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * 统一串行持有 DocumentSession，负责开关文档、按宽度重排、增量更新、落盘与只读预览。
 */
internal class DocumentRepository(
    context: Context,
    private val openDocumentSession: suspend (String, String) -> DocumentSession,
    private val vaultKnowledgeMarkup: suspend (String, String) -> KnowledgeMarkupInfo,
    private val onSavedContent: suspend (String, String) -> Unit,
    private val onContentMutated: () -> Unit,
    private val openMemoryDocumentSession: suspend (String?, String, String) -> DocumentSession = { _, _, _ ->
        error("document.memory_unsupported")
    },
) : AutoCloseable {
    private val appContext = context.applicationContext
    private val sessionMutex = Mutex()
    private val closeScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val tabs = mutableMapOf<String, DocumentSession>()
    private val initialIssues = ConcurrentHashMap<String, DocumentIssue>()
    private var preview: DocumentSession? = null
    private var document: DocumentSession? = null
    @Volatile
    private var notePath: String? = null
    @Volatile
    private var closed: Boolean = false

    val currentPath: String? get() = notePath

    fun initialIssue(path: String): DocumentIssue = initialIssues[path] ?: DocumentIssue.NONE

    // The preview session analyzes drafts without changing the save session's
    // disk baseline or publishing uncommitted text to readers and the index.
    suspend fun openEditorDocument(vaultRoot: String, path: String): DocumentSession =
        sessionMutex.withLock {
            check(!closed) { "document.repository_closed" }
            openDocumentSession(vaultRoot, path)
        }

    /** 建立纯内存轻量分析会话（用于透明滑窗或只读源码，零磁盘重读与恢复缓存读写）。 */
    suspend fun openMemoryDocument(vaultRoot: String?, path: String, text: String): DocumentSession =
        sessionMutex.withLock {
            check(!closed) { "document.repository_closed" }
            openMemoryDocumentSession(vaultRoot, path, text)
        }

    suspend fun openNote(
        vaultRoot: String,
        path: String,
        width: Int,
        bodySize: Float,
        activate: Boolean = true,
    ): NoteContent = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            check(!closed) { "document.repository_closed" }
            val existing = tabs[path]
            val session = existing ?: openDocumentSession(vaultRoot, path)
            val content = try {
                if (existing != null) {
                    val update = session.refresh()
                    if (update.text != null) session.acceptExternal(update.revision)
                }
                buildContent(session, vaultRoot, path, width, bodySize)
            } catch (error: Exception) {
                if (existing == null) session.close()
                throw error
            }
            tabs[path] = session
            if (activate) {
                preview?.close()
                preview = null
                document = session
                notePath = path
            }
            content
        }
    }

    private suspend fun buildContent(
        session: DocumentSession,
        root: String,
        path: String,
        width: Int,
        bodySize: Float,
    ): NoteContent {
        val initial = session.initial()
        initialIssues[path] = initial.issue
        val wire: ReadingModel = DebugProbes.traceMainThread("readingModel") {
            session.readingModel()
        }
        val model = ReadingModelDecoder.decodeFull(wire)
        val snapshot = DebugProbes.traceMainThread("readingModel") { session.snapshot() }
        val math = DebugProbes.traceMainThread("readingModel") { session.mathBlocks() }
        val media = DebugProbes.traceMainThread("mediaBlocks") {
            session.mediaBlocks(width.toDouble(), bodySize.toDouble())
        }
        val kind = session.fileKind()
        val knowledge = if (kind != FileKind.PLAIN_TEXT) {
            DebugProbes.traceMainThread("readingModel") { vaultKnowledgeMarkup(path, snapshot.text) }
        } else KnowledgeMarkupInfo(emptyList(), emptyList())
        val outline = DebugProbes.traceMainThread("readingModel") { session.outline() }
        val diagrams = if (kind != FileKind.PLAIN_TEXT) {
            DebugProbes.traceMainThread("readingModel") { diagramBlocks(snapshot.text) }
        } else emptyList()
        val isMmd = kind == FileKind.MERMAID
        val items = buildReaderItems(
            model = model,
            sourceText = snapshot.text,
            media = media,
            math = math,
            knowledge = knowledge,
            diagramBlocks = diagrams,
            documentKey = path,
            documentIsMmd = isMmd,
        )
        return NoteContent(
            vaultPath = root,
            path = path,
            revision = model.revision,
            model = model,
            items = items,
            media = media,
            math = math,
            knowledge = knowledge,
            sourceText = snapshot.text,
            outline = outline,
            readOnlyReason = initial.readOnlyReason,
            diagramBlocks = diagrams,
            width = width,
            bodySize = bodySize,
            isMmd = isMmd,
            isPlainText = kind == FileKind.PLAIN_TEXT,
        )
    }

    suspend fun rebuildForWidth(content: NoteContent, width: Int, bodySize: Float): NoteContent =
        withContext(Dispatchers.IO) {
            sessionMutex.withLock {
                if (content.width == width && content.bodySize == bodySize) return@withLock content
                val media = DebugProbes.traceMainThread("mediaBlocks") {
                    document?.mediaBlocks(width.toDouble(), bodySize.toDouble()) ?: content.media
                }
                val items = buildReaderItems(
                    model = content.model,
                    sourceText = content.sourceText,
                    media = media,
                    math = content.math,
                    knowledge = content.knowledge,
                    diagramBlocks = content.diagramBlocks,
                    documentKey = content.path,
                    documentIsMmd = content.isMmd,
                )
                content.copy(
                    items = items,
                    media = media,
                    width = width,
                    bodySize = bodySize,
                )
            }
        }

    suspend fun refresh(content: NoteContent, width: Int, bodySize: Float): NoteContent? =
        withContext(Dispatchers.IO) {
            sessionMutex.withLock {
                val session = document ?: return@withLock null
                if (notePath != content.path) return@withLock null
                val update = DebugProbes.traceMainThread("readingModel") { session.refresh() }
                val revised = update.revision.toLong()
                if (update.text != null) {
                    DebugProbes.traceMainThread("readingModel") { session.acceptExternal(update.revision) }
                }
                if (revised == content.revision && update.text == null) return@withLock null
                var wire = DebugProbes.traceMainThread("readingModel") {
                    session.readingModelSince(content.revision.toULong())
                }
                val model = try {
                    when {
                        ReadingModelDecoder.isFull(wire) -> ReadingModelDecoder.decodeFull(wire)
                        ReadingModelDecoder.isEmptyDelta(wire) ->
                            content.model.copy(revision = wire.revision.toLong(), rebuilt = wire.rebuilt.toLong())
                        else -> ReadingModelDecoder.applyDelta(content.model, wire)
                    }
                } catch (_: Exception) {
                    wire = DebugProbes.traceMainThread("readingModel") { session.readingModel() }
                    ReadingModelDecoder.decodeFull(wire)
                }
                val snapshot = DebugProbes.traceMainThread("readingModel") { session.snapshot() }
                val math = DebugProbes.traceMainThread("readingModel") { session.mathBlocks() }
                val media = DebugProbes.traceMainThread("mediaBlocks") {
                    session.mediaBlocks(width.toDouble(), bodySize.toDouble())
                }
                val knowledge = if (content.isPlainText) KnowledgeMarkupInfo(emptyList(), emptyList()) else {
                    DebugProbes.traceMainThread("readingModel") { vaultKnowledgeMarkup(content.path, snapshot.text) }
                }
                val outline = DebugProbes.traceMainThread("readingModel") { session.outline() }
                val diagrams = if (content.isPlainText) emptyList() else {
                    DebugProbes.traceMainThread("readingModel") { diagramBlocks(snapshot.text) }
                }
                val items = buildReaderItems(
                    model = model,
                    sourceText = snapshot.text,
                    media = media,
                    math = math,
                    knowledge = knowledge,
                    diagramBlocks = diagrams,
                    documentKey = content.path,
                    documentIsMmd = content.isMmd,
                )
                content.copy(
                    revision = model.revision,
                    model = model,
                    items = items,
                    media = media,
                    math = math,
                    knowledge = knowledge,
                    sourceText = snapshot.text,
                    outline = outline,
                    diagramBlocks = diagrams,
                    width = width,
                    bodySize = bodySize,
                )
            }
        }

    suspend fun outlineRows(): List<OutlineRow> = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            document?.outline()?.headings?.map {
                OutlineRow(it.level.toInt(), it.title, it.start.toInt())
            } ?: emptyList()
        }
    }

    suspend fun sessionText(): String? = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            document?.snapshot()?.text
        }
    }

    suspend fun replaceAndSave(
        text: String,
        temporary: String,
        choice: SaveChoice,
    ): DocumentUpdate? = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            val session = document ?: return@withLock null
            val current = session.snapshot().text
            if (current != text) {
                session.replace(0uL, current.length.toULong(), text)
            }
            val update = session.save(temporary, choice)
            if (update.issue == DocumentIssue.NONE && !update.dirty && update.copyPath == null) {
                notePath?.let { onSavedContent(it, text) }
                onContentMutated()
            } else if (update.copyPath != null) {
                onContentMutated()
            }
            update
        }
    }

    suspend fun refreshSession(): DocumentUpdate? = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            document?.refresh()
        }
    }

    suspend fun acceptExternal(revision: Long): Boolean = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            val session = document ?: return@withLock false
            val update = session.acceptExternal(revision.toULong())
            update.issue == DocumentIssue.NONE
        }
    }

    suspend fun recoverDraft(restore: Boolean): DocumentUpdate? = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            if (closed) return@withLock null
            val session = document ?: return@withLock null
            val update = session.recover(restore)
            notePath?.let { initialIssues[it] = update.issue }
            update
        }
    }

    suspend fun prepareClose(
        text: String?,
        temporary: String,
        writeNote: Boolean,
    ): DocumentUpdate? = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            if (closed) return@withLock null
            val session = document ?: return@withLock null
            if (text != null) {
                val current = session.snapshot().text
                if (current != text) {
                    session.replace(0uL, current.length.toULong(), text)
                }
            }
            session.prepareClose(temporary, writeNote)
        }
    }

    suspend fun useDiskVersion(): DocumentUpdate? = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            val session = document ?: return@withLock null
            val update = session.useDisk()
            if (update.text != null) {
                session.acceptExternal(update.revision)
                onContentMutated()
            }
            update
        }
    }

    fun cleanupExternalPreview() {
        runCatching {
            File(appContext.cacheDir, "external-preview").deleteRecursively()
        }
    }

    suspend fun openExternalPreview(
        fileName: String,
        text: String,
        width: Int,
        bodySize: Float,
        activeVaultPath: String?,
    ): NoteContent = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            check(!closed) { "document.repository_closed" }
            preview?.close()
            preview = null
            val directory = File(appContext.cacheDir, "external-preview").apply {
                if (exists()) deleteRecursively()
                mkdirs()
            }
            val base = fileName.substringAfterLast('/').ifBlank { "preview.md" }
            val cleaned = base.replace(Regex("[^\\p{L}\\p{N}._ -]"), "_").take(100)
                .ifBlank { "preview.md" }
            val safe = if (ReadableFile.fromPath(cleaned) != null) cleaned else "$cleaned.md"
            File(directory, safe).writeText(text)
            val session = openDocumentSession(directory.absolutePath, safe)
            preview = session
            document = session
            notePath = null
            buildContent(session, directory.absolutePath, safe, width, bodySize).copy(
                readOnlyReason = "preview.external",
                externalPreview = true,
                vaultPath = activeVaultPath ?: directory.absolutePath,
            )
        }
    }

    suspend fun closeDocument() = withContext(Dispatchers.IO) {
        sessionMutex.withLock { closeDocumentLocked() }
    }

    suspend fun closeTab(path: String) = withContext(Dispatchers.IO) {
        sessionMutex.withLock {
            tabs.remove(path)?.close()
            initialIssues.remove(path)
            if (notePath == path) {
                notePath = null
                document = null
            }
        }
    }

    private fun closeDocumentLocked() {
        tabs.values.forEach { runCatching { it.close() } }
        tabs.clear()
        initialIssues.clear()
        runCatching { preview?.close() }
        preview = null
        document = null
        notePath = null
    }

    override fun close() {
        if (closed) return
        closed = true
        closeScope.launch(NonCancellable) {
            sessionMutex.withLock {
                closeDocumentLocked()
            }
            cleanupExternalPreview()
        }
    }
}
