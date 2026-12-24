// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.data

import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.core.EmbedContentInfo
import io.github.groundgrounder.hortus.core.KnowledgeMarkupInfo
import io.github.groundgrounder.hortus.core.SearchCancellation
import io.github.groundgrounder.hortus.core.SourceLinkResolutionInfo
import io.github.groundgrounder.hortus.core.TreeBatch
import io.github.groundgrounder.hortus.core.TreeEntry
import io.github.groundgrounder.hortus.core.VaultHandle
import io.github.groundgrounder.hortus.core.WorkspaceCore
import io.github.groundgrounder.hortus.core.model.BacklinkRow
import io.github.groundgrounder.hortus.core.model.QuickRow
import io.github.groundgrounder.hortus.core.model.SearchRow
import io.github.groundgrounder.hortus.core.model.SearchSnippet
import io.github.groundgrounder.hortus.core.model.TagNoteRow
import io.github.groundgrounder.hortus.core.model.TagRow
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.nio.file.Files
import java.nio.file.Path
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

/**
 * 引用计数托管原生 VaultHandle：只有标记 retire 且所有并发原生调用（含 scan 与 search）
 * 全部退出后，才会精确调用一次 handle.close()，根除 use-after-close 竞态。
 */
internal class ManagedVaultHandle<H>(
    val handle: H,
    private val stopWatching: (H) -> Unit,
    private val closeNative: (H) -> Unit,
) {
    private val activeCalls = AtomicInteger(0)
    private val retired = AtomicBoolean(false)
    private val closed = AtomicBoolean(false)

    fun tryAcquire(): Boolean {
        while (true) {
            if (retired.get()) return false
            val current = activeCalls.get()
            if (activeCalls.compareAndSet(current, current + 1)) {
                if (!retired.get()) return true
                release()
                return false
            }
        }
    }

    fun release() {
        val remaining = activeCalls.decrementAndGet()
        if (remaining == 0 && retired.get()) {
            closeOnce()
        }
    }

    fun retire() {
        if (retired.compareAndSet(false, true)) {
            runCatching { stopWatching(handle) }
        }
        if (activeCalls.get() == 0) {
            closeOnce()
        }
    }

    private fun closeOnce() {
        if (closed.compareAndSet(false, true)) {
            runCatching { closeNative(handle) }
        }
    }

    val isClosed: Boolean get() = closed.get()
    val isRetired: Boolean get() = retired.get()
}

/**
 * 统一串行持有 VaultHandle，负责目录扫描、全文检索与反链标签索引。
 * 使用自身独立锁，与 DocumentSession / 图表渲染 / 公式渲染彻底解耦。
 */
internal class VaultRepository(
    private val openVaultHandle: suspend (String) -> VaultHandle,
    private val registerActiveVault: (String, suspend (String, String) -> String?) -> Unit,
    private val unregisterActiveVault: (String) -> Unit,
    private val onVaultReset: () -> Unit,
    private val onVaultMutated: () -> Unit,
) : AutoCloseable {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val closeScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lifecycleMutex = Mutex()
    private val queryMutex = Mutex()

    @Volatile
    private var managed: ManagedVaultHandle<VaultHandle>? = null

    @Volatile
    private var vaultPath: String? = null

    @Volatile
    private var closed = false

    private var scanJob: Job? = null
    private var scanReady = CompletableDeferred<Unit>()
    private val vaultGeneration = AtomicLong(0L)
    private val entries = ConcurrentHashMap<String, TreeEntry>()

    private val _tree = MutableStateFlow<List<TreeEntry>>(emptyList())
    val tree: StateFlow<List<TreeEntry>> = _tree.asStateFlow()

    private val _externalChanges = MutableSharedFlow<String>(extraBufferCapacity = 64)
    val externalChanges: SharedFlow<String> = _externalChanges.asSharedFlow()

    val vaultRoot: String? get() = vaultPath

    private inline fun <T> withAcquiredHandle(
        target: ManagedVaultHandle<VaultHandle>? = managed,
        block: (VaultHandle) -> T,
    ): T? {
        val holder = target ?: return null
        if (!holder.tryAcquire()) return null
        return try {
            block(holder.handle)
        } finally {
            holder.release()
        }
    }

    suspend fun openVault(path: String, rescan: Boolean = false) = withContext(Dispatchers.IO) {
        lifecycleMutex.withLock {
            if (closed) return@withLock
            if (vaultPath == path && managed != null && managed?.isRetired == false && !rescan) return@withLock
            val handle = openVaultHandle(path)
            if (closed) {
                runCatching {
                    handle.stopWatching()
                    handle.close()
                }
                return@withLock
            }
            val previousManaged = managed
            val previousScan = scanJob
            scanJob = null
            vaultPath?.let(unregisterActiveVault)
            vaultGeneration.incrementAndGet()
            previousManaged?.retire()
            previousScan?.cancel()
            withTimeoutOrNull(3_000L) { previousScan?.join() }
            queryMutex.withLock {
                managed = null
                vaultPath = null
                entries.clear()
                _tree.value = emptyList()
                onVaultReset()
                val generation = vaultGeneration.incrementAndGet()
                val nextManaged = ManagedVaultHandle(
                    handle = handle,
                    stopWatching = { it.stopWatching() },
                    closeNative = { it.close() },
                )
                managed = nextManaged
                vaultPath = path
                registerActiveVault(path) { source, target -> resolveLink(source, target) }
                scanReady = CompletableDeferred()
                scanJob = scope.launch { scan(nextManaged, generation) }
            }
        }
    }

    private suspend fun scan(holder: ManagedVaultHandle<VaultHandle>, generation: Long) {
        try {
            while (!closed && vaultGeneration.get() == generation && managed === holder && !holder.isRetired) {
                val batches: List<TreeBatch> = withAcquiredHandle(holder) { handle ->
                    DebugProbes.traceMainThread("vaultScan") {
                        handle.waitForBatches()
                    }
                } ?: break
                if (batches.isEmpty()) break
                if (closed || vaultGeneration.get() != generation || managed !== holder || holder.isRetired) break
                var changed = false
                for (batch in batches) {
                    if (closed || vaultGeneration.get() != generation || managed !== holder || holder.isRetired) break
                    if (batch.upserted.isNotEmpty() || batch.removed.isNotEmpty()) {
                        queryMutex.withLock {
                            if (!closed && vaultGeneration.get() == generation && managed === holder) {
                                withAcquiredHandle(holder) { handle ->
                                    handle.updateSearchIndex(
                                        batch.upserted.map { it.path },
                                        batch.removed,
                                    )
                                }
                            }
                        }
                        if (!closed && vaultGeneration.get() == generation && managed === holder) {
                            onVaultMutated()
                        }
                    }
                    for (entry in batch.upserted) {
                        entries[entry.path] = entry
                        changed = true
                        _externalChanges.tryEmit(entry.path)
                    }
                    for (removed in batch.removed) {
                        entries.remove(removed)
                        changed = true
                        _externalChanges.tryEmit(removed)
                    }
                    if (batch.scanComplete) scanReady.complete(Unit)
                }
                if (changed && !closed && vaultGeneration.get() == generation && managed === holder) {
                    _tree.value = entries.values.sortedWith(
                        compareBy<TreeEntry> { !it.directory }
                            .thenBy { it.path.lowercase() },
                    )
                }
            }
        } catch (_: Exception) {
            // 关闭库或进程退出时阻塞调用会失败；扫描线程不再有用。
        }
    }

    suspend fun awaitScan() {
        withTimeoutOrNull(15_000) { scanReady.await() }
    }

    suspend fun knowledgeMarkup(path: String, text: String): KnowledgeMarkupInfo =
        withContext(Dispatchers.IO) {
            queryMutex.withLock {
                withAcquiredHandle { handle ->
                    handle.knowledgeMarkup(path, text)
                } ?: KnowledgeMarkupInfo(emptyList(), emptyList())
            }
        }

    suspend fun upsertNoteContent(path: String, text: String) = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            withAcquiredHandle { handle ->
                handle.upsertNoteContent(path, text)
            }
        }
    }

    suspend fun resolveLink(sourcePath: String, rawTarget: String): String? =
        withContext(Dispatchers.IO) {
            queryMutex.withLock {
                try {
                    withAcquiredHandle { handle ->
                        handle.resolveLink(sourcePath, rawTarget).resolvedPath
                    }
                } catch (_: Exception) {
                    null
                }
            }
        }

    suspend fun readNote(path: String): String? = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            try {
                withAcquiredHandle { handle ->
                    handle.readNote(path)
                }
            } catch (_: Exception) {
                null
            }
        }
    }

    suspend fun quickOpen(query: String, limit: Int = 50): List<QuickRow> =
        withContext(Dispatchers.IO) {
            queryMutex.withLock {
                withAcquiredHandle { handle ->
                    handle.quickOpen(query, limit.toUInt()).map { hit ->
                        QuickRow(
                            path = hit.path,
                            title = hit.title,
                            titleMatches = hit.titleMatches.mapNotNull { range ->
                                range.length.toInt().takeIf { it > 0 }?.let {
                                    range.start.toInt() until range.start.toInt() + it
                                }
                            },
                            pathMatches = hit.pathMatches.mapNotNull { range ->
                                range.length.toInt().takeIf { it > 0 }?.let {
                                    range.start.toInt() until range.start.toInt() + it
                                }
                            },
                        )
                    }
                } ?: emptyList()
            }
        }

    suspend fun search(query: String, cancellation: SearchCancellation): List<SearchRow> =
        withContext(Dispatchers.IO) {
            if (closed) return@withContext emptyList()
            val holder = managed ?: return@withContext emptyList()
            // Rust search acquires a read lock; acquire/release guards against concurrent close().
            withAcquiredHandle(holder) { handle ->
                handle.search(query, 8u, cancellation).map { result ->
                    SearchRow(
                        path = result.path,
                        title = result.title,
                        count = result.count.toInt(),
                        matches = result.matches.map { matched ->
                            SearchSnippet(
                                start = matched.start.toInt(),
                                length = matched.length.toInt(),
                                snippet = matched.snippet,
                                snippetStart = matched.snippetStart.toInt(),
                            )
                        },
                    )
                }
            } ?: emptyList()
        }

    suspend fun backlinks(path: String): List<BacklinkRow> = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            withAcquiredHandle { handle ->
                handle.backlinks(path).map { link ->
                    BacklinkRow(
                        source = link.source,
                        title = titleFor(link.source),
                        line = link.line.toInt(),
                        context = link.context,
                        inDiagram = link.inDiagram,
                        embed = link.embed,
                        startUtf16 = link.startUtf16.toInt(),
                        lengthUtf16 = link.lengthUtf16.toInt(),
                    )
                }
            } ?: emptyList()
        }
    }

    suspend fun tags(): List<TagRow> = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            withAcquiredHandle { handle ->
                handle.tags().map { summary ->
                    TagRow(
                        tag = summary.tag,
                        raw = summary.raw,
                        count = summary.count.toInt(),
                        notes = summary.notes,
                    )
                }
            } ?: emptyList()
        }
    }

    suspend fun notesWithTag(tag: String): List<TagNoteRow> = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            withAcquiredHandle { handle ->
                handle.notesWithTag(tag).map { path -> TagNoteRow(path, titleFor(path)) }
            } ?: emptyList()
        }
    }

    suspend fun resolveEmbedRaw(
        sourcePath: String,
        target: String,
        heading: String?,
        alias: String?,
        ancestors: List<String>,
        width: Double,
        size: Double,
    ): EmbedContentInfo? = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            withAcquiredHandle { handle ->
                handle.resolveEmbed(
                    sourcePath = sourcePath,
                    rawTarget = target,
                    heading = heading,
                    alias = alias,
                    ancestors = ancestors,
                    maxDepth = 8u,
                    width = width,
                    size = size,
                )
            }
        }
    }

    suspend fun resolveWikiSourceLink(
        source: String,
        target: String,
        heading: String?,
    ): SourceLinkResolutionInfo? = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            withAcquiredHandle { handle ->
                handle.resolveWikiSourceLink(source, target, heading, false)
            }
        }
    }

    suspend fun createNote(parent: String, name: String): TreeEntry? = mutate { handle ->
        handle.createNote(parent, name).also { entry ->
            entries[entry.path] = entry
            handle.upsertNoteContent(entry.path, "")
        }
    }

    suspend fun createFolder(parent: String, name: String): TreeEntry? = mutate { handle ->
        handle.createFolder(parent, name).also { entries[it.path] = it }
    }

    internal data class RenameResult(
        val entry: TreeEntry,
        val incompleteLinks: Boolean,
        val rewrittenPaths: List<String> = emptyList(),
    )

    suspend fun renameEntry(
        entry: TreeEntry,
        name: String,
        temporary: String,
    ): RenameResult? = mutate { handle ->
        val newPath = listOf(entry.parent, name).filter(String::isNotEmpty).joinToString("/")
        if (entry.path == newPath) return@mutate RenameResult(entry, false)
        val plan = if (entry.directory) {
            handle.planFolderRenameLinks(entry.path, newPath)
        } else {
            handle.planRenameLinks(entry.path, newPath)
        }
        val renamed = handle.renameEntry(entry.path, name)
        val links = runCatching {
            if (entry.directory) {
                handle.applyFolderRenameLinksIn(entry.path, renamed.path, emptyList(), temporary)
            } else {
                handle.applyRenameLinksIn(entry.path, renamed.path, emptyList(), temporary)
            }
        }
        val updated = links.getOrNull()
        val removed = entries.values.filter { matchesEntry(it.path, entry) }
        removed.forEach { old -> entries.remove(old.path) }
        entries[renamed.path] = renamed
        if (entry.directory) {
            removed.filterNot { it.path == entry.path }.forEach { old ->
                val path = renamed.path + old.path.removePrefix(entry.path)
                val parent = path.substringBeforeLast('/', "")
                entries[path] = old.copy(path = path, parent = parent)
            }
        }
        handle.updateSearchIndex(
            entries.values.filter { matchesEntry(it.path, renamed) }.map { it.path } +
                updated?.updated.orEmpty(),
            removed.map { it.path },
        )
        RenameResult(
            renamed,
            (plan.totalRewrites > 0uL && updated == null) ||
                !updated?.failed.isNullOrEmpty() || !updated?.skipped.isNullOrEmpty(),
            updated?.updated.orEmpty(),
        )
    }

    suspend fun resolveDeleteTarget(entry: TreeEntry): String? = withContext(Dispatchers.IO) {
        queryMutex.withLock {
            withAcquiredHandle { handle -> handle.resolveTrashTarget(entry.path) }
        }
    }

    suspend fun deleteEntry(entry: TreeEntry, confirmedPath: String): Boolean = mutate { handle ->
        val verified = handle.resolveTrashTarget(entry.path)
        if (verified != confirmedPath) return@mutate false
        val path = File(verified).toPath()
        if (Files.isDirectory(path, java.nio.file.LinkOption.NOFOLLOW_LINKS) != entry.directory) {
            return@mutate false
        }
        // Files.walk does not follow symlinks. Remove each link itself, never its destination.
        Files.walk(path).use { paths ->
            paths.sorted(Comparator.reverseOrder<Path>()).forEach(Files::delete)
        }
        val removed = entries.keys.filter { matchesEntry(it, entry) }
        removed.forEach { entries.remove(it) }
        handle.updateSearchIndex(emptyList(), removed)
        true
    } ?: false

    private suspend fun <T> mutate(change: (VaultHandle) -> T): T? = withContext(Dispatchers.IO) {
        lifecycleMutex.withLock {
            if (closed) return@withLock null
            queryMutex.withLock query@{
                val holder = managed ?: return@query null
                withAcquiredHandle(holder) { handle ->
                    change(handle).also {
                        _tree.value = entries.values.sortedWith(
                            compareBy<TreeEntry> { !it.directory }.thenBy { it.path.lowercase() },
                        )
                        onVaultMutated()
                    }
                }
            }
        }
    }

    private fun titleFor(path: String): String =
        entries[path]?.name?.substringBeforeLast('.')
            ?: path.substringAfterLast('/').substringBeforeLast('.')

    override fun close() {
        if (closed) return
        closed = true
        vaultPath?.let(unregisterActiveVault)
        vaultGeneration.incrementAndGet()
        val holder = managed
        val activeScan = scanJob
        scanJob = null
        managed = null
        vaultPath = null
        entries.clear()
        holder?.retire()
        activeScan?.cancel()
        closeScope.launch(NonCancellable) {
            withTimeoutOrNull(3_000L) { activeScan?.join() }
            lifecycleMutex.withLock {
                queryMutex.withLock {
                    holder?.retire()
                }
            }
            scope.cancel()
        }
    }
}

internal fun matchesEntry(path: String, entry: TreeEntry): Boolean =
    path == entry.path || (entry.directory && path.startsWith(entry.path + "/"))
