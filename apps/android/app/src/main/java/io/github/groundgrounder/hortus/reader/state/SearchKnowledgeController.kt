// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

import android.os.SystemClock
import io.github.groundgrounder.hortus.DebugProbes
import io.github.groundgrounder.hortus.core.SearchCancellation
import io.github.groundgrounder.hortus.core.model.NoteContent
import io.github.groundgrounder.hortus.core.model.QuickRow
import io.github.groundgrounder.hortus.data.DocumentRepository
import io.github.groundgrounder.hortus.data.VaultRepository
import io.github.groundgrounder.hortus.reader.model.KnowledgeState
import io.github.groundgrounder.hortus.reader.model.KnowledgeTab
import io.github.groundgrounder.hortus.reader.model.SearchState
import io.github.groundgrounder.hortus.reader.model.SearchTab
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal interface SearchBackend {
    fun newCancel(): () -> Unit
    suspend fun quickOpen(query: String, limit: Int): List<QuickRow>
    suspend fun search(query: String, cancel: () -> Unit): List<io.github.groundgrounder.hortus.core.model.SearchRow>
}

private class RepositorySearchBackend(private val vaultRepository: VaultRepository?) : SearchBackend {
    private val active = java.util.Collections.synchronizedMap(
        java.util.IdentityHashMap<() -> Unit, SearchCancellation>(),
    )
    override fun newCancel(): () -> Unit {
        val native = SearchCancellation()
        lateinit var fn: () -> Unit
        fn = { active.remove(fn); native.cancel() }
        active[fn] = native
        return fn
    }
    override suspend fun quickOpen(query: String, limit: Int): List<QuickRow> =
        DebugProbes.traceMainThread("quickOpen") { checkNotNull(vaultRepository).quickOpen(query, limit) }
    override suspend fun search(query: String, cancel: () -> Unit): List<io.github.groundgrounder.hortus.core.model.SearchRow> {
        val native = active[cancel] ?: SearchCancellation()
        return DebugProbes.traceMainThread("search") { checkNotNull(vaultRepository).search(query, native) }
    }
}

/**
 * 独立管理搜索防抖取消（SearchCancellation）与大纲/反链/标签异步加载。
 */
internal class SearchKnowledgeController(
    private val scope: CoroutineScope,
    private val vaultRepository: VaultRepository?,
    private val documentRepository: DocumentRepository?,
    private val currentContent: () -> NoteContent?,
    private val liveOutline: () -> List<io.github.groundgrounder.hortus.core.model.OutlineRow>? = { null },
    private val searchBackend: SearchBackend = RepositorySearchBackend(vaultRepository),
    private val nowMs: () -> Long = { SystemClock.uptimeMillis() },
) {
    private val _searchState = MutableStateFlow(SearchState())
    val searchState: StateFlow<SearchState> = _searchState.asStateFlow()

    private val _sidebarSearchState = MutableStateFlow(SearchState(tab = SearchTab.FULL))
    val sidebarSearchState: StateFlow<SearchState> = _sidebarSearchState.asStateFlow()

    private val _knowledgeState = MutableStateFlow(KnowledgeState())
    val knowledgeState: StateFlow<KnowledgeState> = _knowledgeState.asStateFlow()

    private var searchJob: Job? = null
    private var searchCancel: (() -> Unit)? = null
    private var sidebarSearchJob: Job? = null
    private var sidebarSearchCancel: (() -> Unit)? = null
    private var knowledgeJob: Job? = null
    private var tagJob: Job? = null

    fun reset() {
        cancelAll()
        _searchState.value = SearchState()
        _sidebarSearchState.value = SearchState(tab = SearchTab.FULL)
        _knowledgeState.value = KnowledgeState()
    }

    fun cancelAll() {
        searchJob?.cancel()
        searchCancel?.invoke()
        searchCancel = null
        sidebarSearchJob?.cancel()
        sidebarSearchCancel?.invoke()
        sidebarSearchCancel = null
        knowledgeJob?.cancel()
        tagJob?.cancel()
    }

    fun showSidebarSearch() {
        _sidebarSearchState.value = _sidebarSearchState.value.copy(tab = SearchTab.FULL)
        if (_sidebarSearchState.value.query.isNotBlank() && _sidebarSearchState.value.full.isEmpty()) {
            runSearch(sidebar = true, immediate = true)
        }
    }

    fun setSidebarSearchQuery(query: String) {
        _sidebarSearchState.value = _sidebarSearchState.value.copy(query = query, tab = SearchTab.FULL)
        runSearch(sidebar = true, immediate = false)
    }

    fun openSearch(isEditing: Boolean) {
        if (isEditing) return
        _searchState.value = _searchState.value.copy(open = true, tab = SearchTab.QUICK)
        runSearch(sidebar = false, immediate = true)
    }

    fun closeSearch() {
        searchJob?.cancel()
        searchCancel?.invoke()
        searchCancel = null
        _searchState.value = _searchState.value.copy(open = false, running = false)
    }

    fun setSearchTab(tab: SearchTab) {
        if (_searchState.value.tab == tab) return
        _searchState.value = _searchState.value.copy(tab = tab)
        runSearch(sidebar = false, immediate = true)
    }

    fun setSearchQuery(query: String) {
        _searchState.value = _searchState.value.copy(query = query)
        runSearch(sidebar = false, immediate = false)
    }

    private fun runSearch(sidebar: Boolean, immediate: Boolean) {
        val target = if (sidebar) _sidebarSearchState else _searchState
        if (sidebar) {
            sidebarSearchJob?.cancel()
            sidebarSearchCancel?.invoke()
        } else {
            searchJob?.cancel()
            searchCancel?.invoke()
        }
        val prev = target.value
        val hadRunning = prev.running
        val generation = prev.generation + 1
        val query = prev.query
        val tab = if (sidebar) SearchTab.FULL else prev.tab
        val cancel = searchBackend.newCancel()
        if (sidebar) sidebarSearchCancel = cancel else searchCancel = cancel
        target.value = prev.copy(
            generation = generation,
            running = tab == SearchTab.FULL && query.isNotBlank(),
            cancelled = prev.cancelled + if (hadRunning) 1 else 0,
        )
        if (tab == SearchTab.FULL && query.isBlank()) {
            target.value = target.value.copy(full = emptyList(), running = false)
            return
        }
        val job = scope.launch {
            try {
                if (!immediate) delay(140)
                val started = nowMs()
                val pair = withContext(Dispatchers.IO) {
                    if (tab == SearchTab.QUICK) {
                        searchBackend.quickOpen(query, 50) to emptyList()
                    } else {
                        emptyList<QuickRow>() to searchBackend.search(query, cancel)
                    }
                }
                val elapsedMs = nowMs() - started
                DebugProbes.recordSearchMicros(elapsedMs)
                val latest = target.value
                if (generation != latest.generation || latest.tab != tab) {
                    target.value = latest.copy(
                        staleDiscarded = latest.staleDiscarded + 1,
                        running = false,
                    )
                    return@launch
                }
                target.value = latest.copy(
                    quick = pair.first,
                    full = pair.second,
                    running = false,
                )
                val summary = when (tab) {
                    SearchTab.QUICK -> pair.first.firstOrNull()?.let {
                        "quick:${it.path}:${pair.first.size}"
                    } ?: "quick:none"
                    SearchTab.FULL -> pair.second.firstOrNull()?.let {
                        "full:${it.path}:${it.count}:${pair.second.size}"
                    } ?: "full:none"
                }
                DebugProbes.recordQuerySummary(summary, elapsedMs)
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                if (generation == target.value.generation) {
                    target.value = target.value.copy(running = false)
                }
            }
        }
        if (sidebar) sidebarSearchJob = job else searchJob = job
    }

    fun openKnowledge(tab: KnowledgeTab, tag: String? = null, sheet: Boolean = true, isEditing: Boolean = false) {
        if (isEditing && tab != KnowledgeTab.OUTLINE) return
        _knowledgeState.value = _knowledgeState.value.copy(open = sheet, tab = tab, selectedTag = tag)
        loadKnowledge(tab, tag)
    }

    fun updateLiveOutline(rows: List<io.github.groundgrounder.hortus.core.model.OutlineRow>) {
        _knowledgeState.value = _knowledgeState.value.copy(outline = rows)
    }

    fun closeKnowledge() {
        knowledgeJob?.cancel()
        tagJob?.cancel()
        _knowledgeState.value = _knowledgeState.value.copy(open = false)
    }

    fun selectKnowledgeTab(tab: KnowledgeTab) {
        _knowledgeState.value = _knowledgeState.value.copy(tab = tab)
        loadKnowledge(tab, _knowledgeState.value.selectedTag)
    }

    fun selectTag(tag: String) {
        if (tag.isEmpty()) {
            tagJob?.cancel()
            _knowledgeState.value = _knowledgeState.value.copy(selectedTag = null, tagNotes = emptyList())
            return
        }
        _knowledgeState.value = _knowledgeState.value.copy(selectedTag = tag)
        loadTagNotes(tag)
    }

    fun loadKnowledge(tab: KnowledgeTab, tag: String?) {
        val content = currentContent()
        knowledgeJob?.cancel()
        _knowledgeState.value = _knowledgeState.value.copy(loading = true, tab = tab, selectedTag = tag)
        knowledgeJob = scope.launch {
            try {
                val draftOutline = liveOutline()
                val loaded = withContext(Dispatchers.IO) {
                    val outline = draftOutline ?: DebugProbes.traceMainThread("outline") {
                        documentRepository?.outlineRows().orEmpty()
                    }
                    val backlinks = DebugProbes.traceMainThread("backlinks") {
                        content?.let { vaultRepository?.backlinks(it.path) }.orEmpty()
                    }
                    val tags = DebugProbes.traceMainThread("tags") { vaultRepository?.tags().orEmpty() }
                    Triple(outline, backlinks, tags)
                }
                if (currentContent()?.path != content?.path) return@launch
                val latestOutline = liveOutline() ?: loaded.first
                _knowledgeState.value = _knowledgeState.value.copy(
                    outline = latestOutline,
                    backlinks = loaded.second,
                    tags = loaded.third,
                    loading = false,
                )
                if (tag != null) loadTagNotes(tag)
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                _knowledgeState.value = _knowledgeState.value.copy(loading = false)
            }
        }
    }

    private fun loadTagNotes(tag: String) {
        tagJob?.cancel()
        tagJob = scope.launch {
            try {
                val notes = withContext(Dispatchers.IO) {
                    DebugProbes.traceMainThread("tags") { vaultRepository?.notesWithTag(tag).orEmpty() }
                }
                if (_knowledgeState.value.selectedTag == tag) {
                    _knowledgeState.value = _knowledgeState.value.copy(tagNotes = notes)
                }
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                Unit
            }
        }
    }

    suspend fun awaitSearchIdle() {
        searchJob?.join()
        sidebarSearchJob?.join()
    }

    suspend fun awaitKnowledgeIdle() {
        knowledgeJob?.join()
        tagJob?.join()
    }
}
