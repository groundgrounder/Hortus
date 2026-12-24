// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.state

import android.content.Context
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.agent.agentCode
import io.github.groundgrounder.hortus.agent.isHistoryCancellation
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.AgentHistorySearchQueryInfo
import io.github.groundgrounder.hortus.core.ReviewCancellation
import io.github.groundgrounder.hortus.core.ReviewDiffHunk
import io.github.groundgrounder.hortus.core.ReviewEntryDetail
import io.github.groundgrounder.hortus.core.ReviewEntryInfo
import io.github.groundgrounder.hortus.reader.model.ChangesFeedback
import io.github.groundgrounder.hortus.reader.model.ChangesSessionOption
import io.github.groundgrounder.hortus.reader.model.ChangesState
import io.github.groundgrounder.hortus.reader.model.DiffLineStats
import io.github.groundgrounder.hortus.reader.model.PendingRestoreAction
import io.github.groundgrounder.hortus.reader.model.affectedPathsForEntry
import io.github.groundgrounder.hortus.reader.model.buildRollbackExpectation
import io.github.groundgrounder.hortus.reader.model.changesErrorLabel
import io.github.groundgrounder.hortus.reader.model.computeDiffLineStats
import io.github.groundgrounder.hortus.reader.model.entryLineStatsKey
import io.github.groundgrounder.hortus.reader.model.isReviewStaleError
import io.github.groundgrounder.hortus.reader.model.summarizeSessionRollback
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicLong

internal class ChangesDetailCache<T> {
    private var generation = 0L
    private val entries = HashMap<String, T>()
    fun get(key: String): T? = entries[key]
    fun put(key: String, value: T, expectedGeneration: Long) {
        if (generation == expectedGeneration) entries[key] = value
    }
    fun currentGeneration(): Long = generation
    fun retainKeys(validKeys: Set<String>) { entries.keys.retainAll(validKeys) }
    fun clear() { generation += 1L; entries.clear() }
}

internal class ChangesController(
    context: Context,
    private val scope: CoroutineScope,
    private val services: HortusServices,
    private val currentVault: () -> String?,
    private val preferredSessionId: () -> String?,
    private val stagingDirectory: (String) -> String?,
    private val hasUnsavedEdits: (Set<String>) -> Boolean,
    private val draftGeneration: () -> Long = { 0L },
    private val onAfterRollback: suspend (root: String, affectedPaths: Set<String>) -> Unit,
) {
    private val appContext = context.applicationContext
    private val _state = MutableStateFlow(ChangesState())
    val state = _state.asStateFlow()

    private val refreshGeneration = AtomicLong(0L)
    private val summaryGeneration = AtomicLong(0L)
    private val detailGeneration = AtomicLong(0L)
    private var refreshJob: Job? = null
    private var summaryJob: Job? = null
    private var detailJob: Job? = null
    private var refreshCancellation: ReviewCancellation? = null
    private var summaryCancellation: ReviewCancellation? = null
    private var detailCancellation: ReviewCancellation? = null
    private val detailCache = ChangesDetailCache<Pair<ReviewEntryDetail, DiffLineStats?>>()
    private var loadedVault: String? = null
    @Volatile
    private var restoreInFlight: Boolean = false

    fun reset() {
        cancelScans()
        detailCache.clear()
        loadedVault = null
        _state.value = ChangesState()
    }

    fun clearFeedback() {
        _state.value = _state.value.copy(errorCode = null, feedback = null)
    }

    fun dismissRestore() {
        _state.value = _state.value.copy(pendingRestore = null)
    }

    fun cancelScans() {
        refreshGeneration.incrementAndGet()
        summaryGeneration.incrementAndGet()
        detailGeneration.incrementAndGet()
        refreshJob?.cancel()
        summaryJob?.cancel()
        detailJob?.cancel()
        refreshCancellation?.cancel()
        summaryCancellation?.cancel()
        detailCancellation?.cancel()
        refreshJob = null
        summaryJob = null
        detailJob = null
        refreshCancellation = null
        summaryCancellation = null
        detailCancellation = null
    }

    fun activate(preferred: String? = null): Job {
        val vault = currentVault()
        if (vault == null) {
            reset()
            return scope.launch { }
        }
        if (loadedVault != vault) {
            cancelScans()
            detailCache.clear()
            loadedVault = vault
            _state.value = ChangesState()
        }
        return refreshSessionsAndSummary(preferred ?: _state.value.selectedSessionId ?: preferredSessionId())
    }

    fun refresh(): Job {
        detailCache.clear()
        return refreshSessionsAndSummary(_state.value.selectedSessionId ?: preferredSessionId())
    }

    fun selectSession(sessionId: String): Job {
        if (_state.value.selectedSessionId == sessionId) {
            return if (_state.value.summary == null) refreshSummary() else scope.launch { }
        }
        cancelScans()
        detailCache.clear()
        _state.value = _state.value.copy(
            selectedSessionId = sessionId,
            summary = null,
            selectedEntryId = null,
            detail = null,
            lineStats = emptyMap(),
            errorCode = null,
            feedback = null,
        )
        return refreshSummary()
    }

    fun selectEntry(entryId: String): Job {
        _state.value = _state.value.copy(selectedEntryId = entryId, errorCode = null)
        return loadDetail(entryId)
    }

    fun requestRestoreHunk(hunkIndex: Int, hunk: ReviewDiffHunk) {
        val snapshot = _state.value
        val session = snapshot.selectedSession ?: return
        val entry = snapshot.selectedEntry ?: return
        if (!snapshot.canRestoreCurrentHunks) {
            if (snapshot.sessionActive) _state.value = snapshot.copy(errorCode = "history.session_active")
            return
        }
        _state.value = snapshot.copy(
            pendingRestore = PendingRestoreAction.Hunk(
                sessionId = session.id,
                path = entry.newPath ?: entry.id,
                oldPath = entry.oldPath,
                expectation = buildRollbackExpectation(entry),
                hunkIndex = hunkIndex,
                hunk = hunk,
                affectedPaths = affectedPathsForEntry(entry),
            ),
            errorCode = null,
            feedback = null,
        )
    }

    fun requestRestoreEntry(entry: ReviewEntryInfo) {
        val snapshot = _state.value
        val session = snapshot.selectedSession ?: return
        if (snapshot.sessionActive) {
            _state.value = snapshot.copy(errorCode = "history.session_active")
            return
        }
        if (snapshot.restoring || !session.usable) return
        _state.value = snapshot.copy(
            pendingRestore = PendingRestoreAction.Entry(
                sessionId = session.id,
                expectation = buildRollbackExpectation(entry),
                affectedPaths = affectedPathsForEntry(entry),
            ),
            errorCode = null,
            feedback = null,
        )
    }

    fun requestRestoreAll() {
        val snapshot = _state.value
        val session = snapshot.selectedSession ?: return
        val entries = snapshot.summary?.entries.orEmpty()
        if (snapshot.sessionActive) {
            _state.value = snapshot.copy(errorCode = "history.session_active")
            return
        }
        if (!snapshot.canRestoreAll || entries.isEmpty()) return
        _state.value = snapshot.copy(
            pendingRestore = PendingRestoreAction.Session(
                sessionId = session.id,
                expectations = entries.map(::buildRollbackExpectation),
                affectedPaths = entries.flatMap(::affectedPathsForEntry).toSet(),
            ),
            errorCode = null,
            feedback = null,
        )
    }

    fun confirmRestore(action: PendingRestoreAction): Job = scope.launch {
        val vault = currentVault() ?: return@launch
        val current = _state.value
        if (restoreInFlight || current.restoring) return@launch
        val sessionState = current.sessions.firstOrNull { it.session.id == action.sessionId }?.session?.state
        if (sessionState == "running" || sessionState == "preparing") {
            _state.value = current.copy(pendingRestore = null, errorCode = "history.session_active")
            return@launch
        }
        val expectedDraftGen = draftGeneration()
        if (hasUnsavedEdits(action.affectedPaths)) {
            _state.value = current.copy(pendingRestore = null, errorCode = "changes.unsaved_edits")
            return@launch
        }
        // Claim the restore slot before suspending to resolve the staging directory.
        restoreInFlight = true
        _state.value = current.copy(pendingRestore = null, restoring = true, errorCode = null, feedback = null)
        var cancellation: ReviewCancellation? = null
        try {
            val temporary = withContext(Dispatchers.IO) { stagingDirectory(vault) }
            if (temporary == null) {
                _state.value = _state.value.copy(restoring = false, errorCode = "agent.staging_failed")
                return@launch
            }
            if (currentVault() != vault || _state.value.selectedSessionId != action.sessionId) {
                _state.value = _state.value.copy(restoring = false)
                return@launch
            }
            if (hasUnsavedEdits(action.affectedPaths) || draftGeneration() != expectedDraftGen) {
                _state.value = _state.value.copy(restoring = false, errorCode = "changes.unsaved_edits")
                return@launch
            }
            val activeCancellation = ReviewCancellation()
            cancellation = activeCancellation
            when (action) {
                is PendingRestoreAction.Hunk -> {
                    withContext(Dispatchers.IO) {
                        services.withWorkspace {
                            it.rollbackAgentSessionHunk(
                                action.sessionId,
                                action.path,
                                action.oldPath,
                                action.expectation,
                                action.hunkIndex.toUInt(),
                                action.hunk,
                                temporary,
                                activeCancellation,
                            )
                        }
                    }
                    onAfterRollback(vault, action.affectedPaths)
                    detailCache.clear()
                    _state.value = _state.value.copy(
                        restoring = false,
                        feedback = ChangesFeedback(appContext.getString(R.string.changes_restored_block, action.path)),
                    )
                    refreshSessionsAndSummary(action.sessionId).join()
                }
                is PendingRestoreAction.Entry -> {
                    withContext(Dispatchers.IO) {
                        services.withWorkspace {
                            it.rollbackAgentSessionEntry(action.sessionId, action.expectation, temporary, activeCancellation)
                        }
                    }
                    onAfterRollback(vault, action.affectedPaths)
                    detailCache.clear()
                    _state.value = _state.value.copy(
                        restoring = false,
                        feedback = ChangesFeedback(
                            appContext.getString(R.string.changes_restored_file, action.expectation.path),
                        ),
                    )
                    refreshSessionsAndSummary(action.sessionId).join()
                }
                is PendingRestoreAction.Session -> {
                    val report = withContext(Dispatchers.IO) {
                        services.withWorkspace {
                            it.rollbackAgentSession(action.sessionId, action.expectations, temporary, activeCancellation)
                        }
                    }
                    val summary = summarizeSessionRollback(report)
                    onAfterRollback(vault, action.affectedPaths)
                    detailCache.clear()
                    val details = buildList {
                        for (path in summary.stalePaths) {
                            add(appContext.getString(R.string.changes_report_stale_item, path))
                        }
                        for ((path, reason) in summary.failureDetails) {
                            val localized = appContext.getString(changesErrorLabel(reason))
                            add(appContext.getString(R.string.changes_report_failed_item, path, localized))
                        }
                    }
                    val message = when {
                        summary.failedCount > 0 -> appContext.getString(
                            R.string.changes_report_partial_failed,
                            summary.revertedCount,
                            summary.staleCount,
                            summary.failedCount,
                        )
                        summary.staleCount > 0 -> appContext.getString(
                            R.string.changes_report_partial_stale,
                            summary.revertedCount,
                            summary.staleCount,
                        )
                        else -> appContext.getString(R.string.changes_report_all_ok, summary.revertedCount)
                    }
                    _state.value = _state.value.copy(
                        restoring = false,
                        lastReport = report,
                        feedback = ChangesFeedback(message, isError = summary.hasErrors, details = details),
                    )
                    refreshSessionsAndSummary(action.sessionId).join()
                }
            }
        } catch (cancelled: CancellationException) {
            _state.value = _state.value.copy(restoring = false)
            throw cancelled
        } catch (failure: Exception) {
            val code = failure.agentCode()
            _state.value = _state.value.copy(
                restoring = false,
                errorCode = code,
            )
            if (isReviewStaleError(code)) {
                refreshSessionsAndSummary(action.sessionId, clearError = false).join()
            }
        } finally {
            restoreInFlight = false
            cancellation?.close()
        }
    }

    private suspend fun <T> withReviewCancellation(
        assign: (ReviewCancellation) -> Unit,
        clearIfCurrent: (ReviewCancellation) -> Unit,
        block: (io.github.groundgrounder.hortus.core.WorkspaceCore, ReviewCancellation) -> T,
    ): T {
        val cancellation = ReviewCancellation()
        assign(cancellation)
        return try {
            withContext(Dispatchers.IO) { services.withWorkspace { core -> block(core, cancellation) } }
        } finally {
            clearIfCurrent(cancellation)
            cancellation.close()
        }
    }

    private fun refreshSessionsAndSummary(wantedId: String?, clearError: Boolean = true): Job {
        val vault = currentVault() ?: return scope.launch { }
        val token = refreshGeneration.incrementAndGet()
        refreshJob?.cancel()
        refreshCancellation?.cancel()
        val job = scope.launch {
            _state.value = _state.value.copy(
                loadingSessions = true,
                errorCode = if (clearError) null else _state.value.errorCode,
            )
            try {
                val (records, metadata) = withReviewCancellation(
                    assign = { refreshCancellation = it },
                    clearIfCurrent = { if (refreshCancellation === it) refreshCancellation = null },
                ) { core, active ->
                    val sessions = core.listAgentSessions(vault)
                    val history = runCatching {
                        core.searchAgentHistory(AgentHistorySearchQueryInfo(vault, "", null, emptyList(), false, 200u), active)
                    }.getOrDefault(emptyList())
                    sessions to history.associateBy { it.detail.base.id }
                }
                if (refreshGeneration.get() != token || currentVault() != vault) return@launch
                val options = records.map { s -> metadata[s.id]?.detail.let { ChangesSessionOption(s, it?.title, it?.adapter) } }
                val chosen = wantedId?.let { id -> options.firstOrNull { it.session.id == id } }
                    ?: options.firstOrNull { it.session.usable } ?: options.firstOrNull()
                val sessionChanged = _state.value.selectedSessionId != chosen?.session?.id
                if (sessionChanged) detailCache.clear()
                _state.value = _state.value.copy(
                    sessions = options,
                    selectedSessionId = chosen?.session?.id,
                    loadingSessions = false,
                    summary = if (sessionChanged) null else _state.value.summary,
                    selectedEntryId = if (sessionChanged) null else _state.value.selectedEntryId,
                    detail = if (sessionChanged) null else _state.value.detail,
                    lineStats = if (sessionChanged) emptyMap() else _state.value.lineStats,
                )
                if (chosen?.session?.usable == true) {
                    refreshSummary(clearError = clearError).join()
                } else {
                    summaryGeneration.incrementAndGet(); detailGeneration.incrementAndGet()
                    summaryJob?.cancel(); detailJob?.cancel()
                    summaryCancellation?.cancel(); detailCancellation?.cancel()
                    detailCache.clear()
                    _state.value = _state.value.copy(loadingSummary = false, loadingDetail = false, summary = null, selectedEntryId = null, detail = null)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                if (refreshGeneration.get() != token || currentVault() != vault) return@launch
                val code = failure.agentCode()
                if (!isHistoryCancellation(code)) _state.value = _state.value.copy(loadingSessions = false, errorCode = code)
            }
        }
        refreshJob = job
        return job
    }

    private fun refreshSummary(clearError: Boolean = true): Job {
        val vault = currentVault() ?: return scope.launch { }
        val session = _state.value.selectedSession
        val token = summaryGeneration.incrementAndGet()
        detailGeneration.incrementAndGet()
        summaryJob?.cancel(); detailJob?.cancel()
        summaryCancellation?.cancel(); detailCancellation?.cancel()
        if (session == null || !session.usable) {
            detailCache.clear()
            _state.value = _state.value.copy(loadingSummary = false, loadingDetail = false, summary = null, selectedEntryId = null, detail = null)
            return scope.launch { }
        }
        _state.value = _state.value.copy(loadingSummary = true, errorCode = if (clearError) null else _state.value.errorCode)
        val job = scope.launch {
            try {
                val summary = withReviewCancellation(
                    assign = { summaryCancellation = it },
                    clearIfCurrent = { if (summaryCancellation === it) summaryCancellation = null },
                ) { core, active ->
                    core.reviewAgentSession(session.id, active)
                }
                if (summaryGeneration.get() != token || currentVault() != vault) return@launch
                val validKeys = summary.entries.mapTo(hashSetOf()) { entryLineStatsKey(session.id, it) }
                detailCache.retainKeys(validKeys)
                val existingSelection = _state.value.selectedEntryId?.takeIf { id -> summary.entries.any { it.id == id } }
                    ?: summary.entries.firstOrNull()?.id
                _state.value = _state.value.copy(
                    summary = summary,
                    selectedEntryId = existingSelection,
                    detail = if (existingSelection == null) null else _state.value.detail,
                    lineStats = _state.value.lineStats.filterKeys { it in validKeys },
                    loadingSummary = false,
                )
                if (existingSelection != null) loadDetail(existingSelection)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                if (summaryGeneration.get() != token || currentVault() != vault) return@launch
                val code = failure.agentCode()
                if (!isHistoryCancellation(code)) _state.value = _state.value.copy(loadingSummary = false, summary = null, detail = null, errorCode = code)
            }
        }
        summaryJob = job
        return job
    }

    private fun loadDetail(entryId: String): Job {
        val vault = currentVault() ?: return scope.launch { }
        val sessionId = _state.value.selectedSessionId ?: return scope.launch { }
        val entry = _state.value.summary?.entries?.firstOrNull { it.id == entryId }
        val token = detailGeneration.incrementAndGet()
        detailJob?.cancel(); detailCancellation?.cancel()
        if (entry == null) {
            _state.value = _state.value.copy(loadingDetail = false, detail = null)
            return scope.launch { }
        }
        val cacheKey = entryLineStatsKey(sessionId, entry)
        detailCache.get(cacheKey)?.let { (detail, stats) ->
            _state.value = _state.value.copy(
                detail = detail, loadingDetail = false,
                lineStats = if (stats != null) _state.value.lineStats + (cacheKey to stats) else _state.value.lineStats,
            )
            return scope.launch { }
        }
        val cacheGen = detailCache.currentGeneration()
        _state.value = _state.value.copy(loadingDetail = true)
        val path = entry.newPath ?: entry.id
        val job = scope.launch {
            try {
                val detail = withReviewCancellation(
                    assign = { detailCancellation = it },
                    clearIfCurrent = { if (detailCancellation === it) detailCancellation = null },
                ) { core, active ->
                    core.reviewAgentSessionEntry(sessionId, path, entry.oldPath, active)
                }
                if (detailGeneration.get() != token || currentVault() != vault || _state.value.selectedEntryId != entryId) return@launch
                val stats = if (detail.text && !detail.binary && !detail.large) computeDiffLineStats(detail.hunks) else null
                detailCache.put(cacheKey, detail to stats, cacheGen)
                _state.value = _state.value.copy(
                    detail = detail, loadingDetail = false,
                    lineStats = if (stats != null) _state.value.lineStats + (cacheKey to stats) else _state.value.lineStats,
                )
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                if (detailGeneration.get() != token || currentVault() != vault) return@launch
                val code = failure.agentCode()
                if (!isHistoryCancellation(code)) _state.value = _state.value.copy(loadingDetail = false, detail = null, errorCode = code)
            }
        }
        detailJob = job
        return job
    }

    internal suspend fun awaitIdle() {
        refreshJob?.join()
        summaryJob?.join()
        detailJob?.join()
    }
}
