// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.AgentHistoryItemInfo
import io.github.groundgrounder.hortus.core.ReviewCancellation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicLong

internal class AgentHistoryController(
    private val scope: CoroutineScope,
    private val services: HortusServices,
    private val currentVault: () -> String?,
    private val activeSessionId: () -> String?,
    private val activeSessionBusy: () -> Boolean,
    private val onHistoryChanged: () -> Unit,
) {
    private val _state = MutableStateFlow(AgentHistoryState())
    val state = _state.asStateFlow()

    private val generation = AtomicLong(0L)
    private var searchJob: Job? = null
    private var searchCancellation: ReviewCancellation? = null

    fun setQuery(value: String) {
        _state.value = _state.value.copy(query = value, errorCode = null)
        scheduleSearch(debounceMs = 140L)
    }

    fun setStateFilter(filter: AgentHistoryStateFilter) {
        if (_state.value.stateFilter == filter) return
        _state.value = _state.value.copy(stateFilter = filter, errorCode = null)
        scheduleSearch(debounceMs = 0L)
    }

    fun setProtocolFilter(filter: AgentHistoryProtocolFilter) {
        if (_state.value.protocolFilter == filter) return
        _state.value = _state.value.copy(protocolFilter = filter, errorCode = null)
        scheduleSearch(debounceMs = 0L)
    }

    fun resetFilters() {
        _state.value = _state.value.copy(
            query = "",
            stateFilter = AgentHistoryStateFilter.ALL,
            protocolFilter = AgentHistoryProtocolFilter.ALL,
            errorCode = null,
            feedback = null,
        )
        scheduleSearch(debounceMs = 0L)
    }

    fun clearFeedback() {
        _state.value = _state.value.copy(errorCode = null, feedback = null)
    }

    fun refreshNow() {
        scheduleSearch(debounceMs = 0L)
    }

    fun cancelInFlight() {
        generation.incrementAndGet()
        searchJob?.cancel()
        searchJob = null
        searchCancellation?.cancel()
        searchCancellation = null
        _state.value = _state.value.copy(loading = false)
    }

    fun scheduleSearch(debounceMs: Long = 140L) {
        val vault = currentVault()
        val token = generation.incrementAndGet()
        searchJob?.cancel()
        searchCancellation?.cancel()
        if (vault == null) {
            searchCancellation = null
            _state.value = _state.value.copy(items = emptyList(), loading = false, errorCode = null)
            return
        }
        val cancellation = ReviewCancellation()
        searchCancellation = cancellation
        val snapshot = _state.value
        val query = buildHistorySearchQuery(vault, snapshot.query, snapshot.stateFilter, snapshot.protocolFilter)
        _state.value = snapshot.copy(loading = true, errorCode = null)
        searchJob = scope.launch {
            try {
                if (debounceMs > 0L) delay(debounceMs)
                if (generation.get() != token || currentVault() != vault) return@launch
                val hits = withContext(Dispatchers.IO) {
                    services.withWorkspace { it.searchAgentHistory(query, cancellation) }
                }
                if (generation.get() != token || currentVault() != vault) return@launch
                _state.value = _state.value.copy(items = hits, loading = false)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                if (generation.get() != token || currentVault() != vault) return@launch
                val code = failure.agentCode()
                if (isHistoryCancellation(code)) return@launch
                _state.value = _state.value.copy(loading = false, errorCode = code)
            } finally {
                if (searchCancellation === cancellation) searchCancellation = null
                cancellation.close()
            }
        }
    }

    fun openRename(item: AgentHistoryItemInfo) {
        _state.value = _state.value.copy(renameTarget = item, errorCode = null, feedback = null)
    }

    fun dismissRename() {
        _state.value = _state.value.copy(renameTarget = null)
    }

    fun confirmRename(id: String, rawTitle: String): Job = scope.launch {
        val trimmed = rawTitle.trim()
        if (trimmed.isEmpty()) {
            _state.value = _state.value.copy(errorCode = "history.invalid_title")
            return@launch
        }
        if (_state.value.busy) return@launch
        _state.value = _state.value.copy(busy = true, errorCode = null, feedback = null)
        try {
            services.withWorkspace { it.renameAgentSession(id, trimmed) }
            _state.value = _state.value.copy(
                busy = false,
                renameTarget = null,
                feedback = AgentHistoryFeedback(R.string.agent_history_renamed),
            )
            onHistoryChanged()
            refreshNow()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            _state.value = _state.value.copy(busy = false, errorCode = failure.agentCode())
        }
    }

    fun requestDelete(item: AgentHistoryItemInfo) {
        if (!canDeleteHistoryItem(item.detail.base.state, item.detail.base.id, activeSessionId())) {
            _state.value = _state.value.copy(errorCode = "history.session_active")
            return
        }
        _state.value = _state.value.copy(deleteTarget = item, errorCode = null, feedback = null)
    }

    fun dismissDelete() {
        _state.value = _state.value.copy(deleteTarget = null)
    }

    fun confirmDelete(item: AgentHistoryItemInfo): Job = scope.launch {
        val id = item.detail.base.id
        if (!canDeleteHistoryItem(item.detail.base.state, id, activeSessionId())) {
            _state.value = _state.value.copy(deleteTarget = null, errorCode = "history.session_active")
            return@launch
        }
        if (_state.value.busy) return@launch
        _state.value = _state.value.copy(busy = true, errorCode = null, feedback = null)
        try {
            val freedBytes = services.withWorkspace { it.deleteAgentSessionChecked(id) }
            _state.value = _state.value.copy(
                busy = false,
                deleteTarget = null,
                feedback = AgentHistoryFeedback(
                    R.string.agent_history_deleted,
                    listOf(formatDecimalBytes(freedBytes)),
                ),
            )
            onHistoryChanged()
            refreshNow()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            _state.value = _state.value.copy(
                busy = false,
                deleteTarget = null,
                errorCode = failure.agentCode(),
            )
        }
    }

    fun requestCleanupPreview(): Job = scope.launch {
        val vault = currentVault() ?: return@launch
        if (_state.value.busy) return@launch
        val excludeIds = activeCleanupExcludeIds(activeSessionId(), activeSessionBusy())
        _state.value = _state.value.copy(busy = true, errorCode = null, feedback = null)
        try {
            val preview = services.withWorkspace {
                it.previewCleanupEndedAgentSessions(vault, excludeIds)
            }
            if (preview.sessionCount == 0uL) {
                _state.value = _state.value.copy(
                    busy = false,
                    cleanupDialog = null,
                    feedback = AgentHistoryFeedback(R.string.agent_history_cleanup_empty),
                )
            } else {
                _state.value = _state.value.copy(
                    busy = false,
                    cleanupDialog = AgentHistoryCleanupDialogState(preview, excludeIds),
                )
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            _state.value = _state.value.copy(busy = false, errorCode = failure.agentCode())
        }
    }

    fun dismissCleanup() {
        _state.value = _state.value.copy(cleanupDialog = null)
    }

    fun confirmCleanup(dialog: AgentHistoryCleanupDialogState): Job = scope.launch {
        val vault = currentVault() ?: return@launch
        if (_state.value.busy) return@launch
        _state.value = _state.value.copy(busy = true, errorCode = null, feedback = null)
        try {
            val report = services.withWorkspace {
                it.cleanupEndedAgentSessions(vault, dialog.preview.sessionIds, dialog.excludedIds)
            }
            val sizeText = formatDecimalBytes(report.reclaimedBytes)
            val feedback = when {
                report.failed.isNotEmpty() -> AgentHistoryFeedback(
                    R.string.agent_history_cleanup_partial,
                    listOf(report.deletedIds.size, sizeText, report.failed.size),
                    AgentHistoryFeedbackKind.ERROR,
                )
                report.skippedActiveIds.isNotEmpty() -> AgentHistoryFeedback(
                    R.string.agent_history_cleanup_done_skipped,
                    listOf(report.deletedIds.size, sizeText, report.skippedActiveIds.size),
                )
                else -> AgentHistoryFeedback(
                    R.string.agent_history_cleanup_done,
                    listOf(report.deletedIds.size, sizeText),
                )
            }
            _state.value = _state.value.copy(busy = false, cleanupDialog = null, feedback = feedback)
            onHistoryChanged()
            refreshNow()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            _state.value = _state.value.copy(
                busy = false,
                cleanupDialog = null,
                errorCode = failure.agentCode(),
            )
        }
    }

    internal suspend fun awaitSearchIdle() {
        searchJob?.join()
    }
}
