// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.app.HortusServices
import io.github.groundgrounder.hortus.core.AgentApprovalDecisionInput
import io.github.groundgrounder.hortus.core.AgentHistoryItemInfo
import io.github.groundgrounder.hortus.core.AgentPermissionMode
import io.github.groundgrounder.hortus.core.ApiAgentEventInfo
import io.github.groundgrounder.hortus.core.ApiAgentProfileInfo
import io.github.groundgrounder.hortus.core.ApiAgentSessionHandle
import io.github.groundgrounder.hortus.core.ApiHistoryMessageInfo
import io.github.groundgrounder.hortus.core.ApiProviderFormat
import io.github.groundgrounder.hortus.core.ApiRequestCancellation
import io.github.groundgrounder.hortus.core.ApiSessionStartConfig
import io.github.groundgrounder.hortus.core.ReviewCancellation
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

internal const val AGENT_STREAM_BATCH_MS = 40L
internal const val AGENT_CLOSING_DRAIN_MS = 2_000L

internal suspend fun drainAgentTurnEvents(
    pollEvent: suspend (UInt) -> ApiAgentEventInfo?,
    queryState: suspend () -> String,
    nowMs: () -> Long,
    isEnding: () -> Boolean,
    onDeltaBatch: (List<ApiAgentEventInfo>) -> Unit,
    onImmediateEvent: suspend (ApiAgentEventInfo) -> Boolean,
    onAbnormalExit: suspend () -> Unit,
    batchWindowMs: Long = AGENT_STREAM_BATCH_MS,
    closingDrainMs: Long = AGENT_CLOSING_DRAIN_MS,
) {
    val pending = ArrayList<ApiAgentEventInfo>()
    var batchStartMs = 0L
    var closingDeadlineMs = 0L
    fun flush() {
        if (pending.isEmpty()) return
        onDeltaBatch(pending.toList())
        pending.clear()
        batchStartMs = 0L
    }
    while (true) {
        val timeout = if (pending.isNotEmpty()) {
            (batchWindowMs - (nowMs() - batchStartMs)).coerceIn(1L, batchWindowMs).toUInt()
        } else 150u
        val event = pollEvent(timeout)
        val now = nowMs()
        if (event == null) {
            if (pending.isNotEmpty() && now - batchStartMs >= batchWindowMs) flush()
            val runtimeState = queryState()
            val timedOutClosing = (isEnding() || runtimeState == "closing") &&
                (if (closingDeadlineMs == 0L) { closingDeadlineMs = now + closingDrainMs; false } else now >= closingDeadlineMs)
            if (!isEnding() && runtimeState != "closing") closingDeadlineMs = 0L
            if (runtimeState == "exited" || timedOutClosing) {
                flush()
                onAbnormalExit()
                return
            }
            continue
        }
        closingDeadlineMs = 0L
        if (event is ApiAgentEventInfo.TextDelta || event is ApiAgentEventInfo.ThoughtDelta) {
            if (pending.isEmpty()) batchStartMs = now
            pending.add(event)
            if (now - batchStartMs >= batchWindowMs) flush()
        } else {
            flush()
            if (onImmediateEvent(event)) return
        }
    }
}

internal data class AgentSessionNotice(
    val messageRes: Int,
    val arg: String? = null,
)

internal data class AgentPanelState(
    val profileId: String? = null,
    val activeSessionId: String? = null,
    val model: String? = null,
    val effort: String? = null,
    val effortOverridden: Boolean = false,
    val mode: AgentPermissionMode = AgentPermissionMode.INTERACTIVE,
    val conversation: AgentConversation = AgentConversation(),
    val busy: Boolean = false,
    val refreshing: Boolean = false,
    val modelList: List<String> = emptyList(),
    val modelsEmpty: Boolean = false,
    val draft: String = "",
    val detachedNote: String? = null,
    val error: String? = null,
    val notice: AgentSessionNotice? = null,
)

internal class AgentSessionController(
    private val services: HortusServices,
    private val stagingDirectory: (String) -> String,
    private val onVaultWritten: (root: String) -> Unit,
    private val currentVault: () -> String? = { null },
    private val onHistoryChanged: () -> Unit = {},
) {
    // The session owns this scope so ViewModel teardown can still finalize the snapshot.
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val _state = MutableStateFlow(AgentPanelState())
    val state = _state.asStateFlow()
    private var active: Session? = null
    private var modelRequest: ApiRequestCancellation? = null
    private var modelJob: Job? = null
    private var pendingControl: Job? = null
    private var profile: ApiAgentProfileInfo? = null
    private var disposed = false
    private var previousClose: Job? = null
    private val lifecycleMutex = Mutex()
    private var sessionGeneration: Long = 0L
    @Volatile
    private var resuming = false

    val history = AgentHistoryController(
        scope = scope,
        services = services,
        currentVault = currentVault,
        activeSessionId = { active?.id },
        activeSessionBusy = { _state.value.busy },
        onHistoryChanged = onHistoryChanged,
    )

    init {
        scope.launch {
            services.agentProfiles.state.collect { profiles ->
                val selected = _state.value.profileId
                val saved = profiles.profiles.firstOrNull { it.id == selected } ?: profiles.preferred()
                if (profile != saved) selectProfile(saved)
            }
        }
        scope.launch {
            services.agentProfiles.models.revision.collect { reloadModels() }
        }
    }

    fun loadProfiles() = scope.launch {
        try {
            services.agentProfiles.reload()
        } catch (failure: Exception) {
            report(failure)
        }
    }

    fun selectProfile(value: ApiAgentProfileInfo?) {
        if (value == profile) return
        profile = value
        newSession()
        _state.value = AgentPanelState(profileId = value?.id)
        reloadModels()
    }

    @Volatile
    var isInputComposing: Boolean = false
        private set

    fun setInputComposing(composing: Boolean) {
        isInputComposing = composing
    }

    fun setDraft(value: String) { _state.value = _state.value.copy(draft = value) }
    fun detachNote(path: String) { _state.value = _state.value.copy(detachedNote = path) }
    fun dismissNotice() { _state.value = _state.value.copy(notice = null) }
    fun setModel(value: String) {
        _state.value = _state.value.copy(model = value)
        control { it.setModel(value) }
    }

    fun setEffort(value: String?) {
        _state.value = _state.value.copy(effort = value, effortOverridden = true)
        control { it.setReasoningEffort(value) }
    }

    fun setMode(value: AgentPermissionMode) {
        _state.value = _state.value.copy(mode = value)
        control { it.setPermissionMode(value) }
    }

    fun resolve(id: ULong, decision: AgentApprovalDecisionInput) = control { it.resolveApproval(id, decision) }

    fun send(root: String?, note: String?) {
        val current = _state.value
        if (disposed || current.busy || resuming || current.draft.isBlank()) return
        val selected = profile ?: return
        if (root == null) {
            _state.value = current.copy(error = "agent.no_vault")
            return
        }
        val text = current.draft.trim()
        val attachment = note?.takeUnless { it == current.detachedNote }
        if (active != null && active?.root != root) {
            closeActive()
        }
        val session = active ?: Session(root, selected).also { active = it }
        val expectedGen = sessionGeneration
        _state.value = current.copy(busy = true, error = null, modelsEmpty = false)
        session.stopRequested = false
        session.work = scope.launch {
            var terminalFailure = false
            try {
                previousClose?.join()
                if (session.ending || session.stopRequested || sessionGeneration != expectedGen) return@launch
                if (session.handle == null) start(session)
                if (session.ending || session.stopRequested || sessionGeneration != expectedGen) return@launch
                val handle = checkNotNull(session.handle)
                do {
                    val controls = pendingControl
                    controls?.join()
                    val options = _state.value
                    withContext(Dispatchers.IO) {
                        handle.setModel(options.model ?: selected.model)
                        handle.setReasoningEffort(if (options.effortOverridden) options.effort else selected.reasoningEffort)
                        handle.setPermissionMode(options.mode)
                    }
                } while (!session.ending && !session.stopRequested && controls !== pendingControl)
                if (session.ending || session.stopRequested || sessionGeneration != expectedGen) return@launch
                // Enqueue the request on IO so FFI never blocks the main thread; cancel immediately if stop raced.
                val turnId = withContext(Dispatchers.IO) {
                    handle.sendTurn(
                        if (attachment == null) text else "Current note (relative path): ${attachment}\n\n$text",
                    )
                }
                session.turn = turnId
                if (session.stopRequested || session.ending || sessionGeneration != expectedGen) {
                    withContext(Dispatchers.IO) { runCatching { handle.cancelTurn(turnId) } }
                    return@launch
                }
                val safeText = session.redact(text)
                val shouldSetTitle = session.conversation.items.isEmpty() && !session.hasExistingTitle
                session.conversation = session.conversation.send(safeText, attachment)
                _state.value = _state.value.copy(
                    draft = "", detachedNote = null, conversation = session.conversation,
                    activeSessionId = session.id,
                )
                readTurn(session, handle)
                if (shouldSetTitle) {
                    try {
                        services.withWorkspace { it.updateAgentSessionTitle(checkNotNull(session.id), safeText) }
                        session.hasExistingTitle = true
                        onHistoryChanged()
                    } catch (failure: Exception) {
                        if (active === session) report(AgentFailure("agent.history_failed"))
                    }
                }
            } catch (failure: Exception) {
                terminalFailure = !session.started || failure.agentCode() == "agent.closed"
                if (terminalFailure) session.outcome = if (session.stopRequested) "cancelled" else "failed"
                if (active === session && !session.stopRequested) report(failure)
            } finally {
                session.turn = null
                if (active === session) {
                    if (terminalFailure) {
                        closeActive(session.outcome)
                    } else {
                        _state.value = _state.value.copy(busy = false)
                    }
                }
            }
        }
    }

    /**
     * 原位续聊指定历史会话：保留原会话 ID 与快照审阅链路，还原对话时间线与
     * `ApiHistoryMessageInfo` 历史上下文；若原配置档已删则回退可用配置档并提示。
     */
    fun resumeSession(
        item: AgentHistoryItemInfo,
        onResumed: () -> Unit = {},
    ): Job = scope.launch {
        if (disposed) return@launch
        val sessionId = item.detail.base.id
        if (active?.id == sessionId) {
            _state.value = _state.value.copy(error = null)
            onResumed()
            return@launch
        }
        if (_state.value.busy || resuming) {
            _state.value = _state.value.copy(error = "agent.turn_busy")
            return@launch
        }
        if (!canResumeHistoryItem(item.hasUsableSnapshot, item.detail.adapter)) {
            _state.value = _state.value.copy(error = "history.incomplete_session")
            return@launch
        }
        if (!lifecycleMutex.tryLock()) {
            _state.value = _state.value.copy(error = "agent.turn_busy")
            return@launch
        }
        resuming = true
        val expectedVault = currentVault()
        val generation = ++sessionGeneration
        fun isStale(): Boolean =
            disposed || sessionGeneration != generation || currentVault() != expectedVault
        try {
            if (services.agentProfiles.state.value.profiles.isEmpty()) {
                services.agentProfiles.reload()
            }
            if (isStale()) return@launch
            val profiles = services.agentProfiles.state.value
            val matchedProfile = item.detail.profileId?.let { id ->
                profiles.profiles.firstOrNull { it.id == id }
            }
            val chosen = matchedProfile ?: profiles.preferred()
            if (chosen == null) {
                _state.value = _state.value.copy(error = "agent.no_profiles")
                return@launch
            }
            val usedFallback = item.detail.profileId != null && matchedProfile == null

            if (!services.agentRecovery.await()) throw AgentFailure("agent.history_failed")
            if (isStale()) return@launch
            closeActive(bumpGeneration = false)
            previousClose?.join()
            if (isStale()) return@launch

            val rawTranscript = services.withWorkspace { it.loadAgentTranscript(sessionId) }
            if (isStale()) return@launch
            val decoded = withContext(Dispatchers.Default) { decodeAgentTranscript(rawTranscript) }
            if (isStale()) return@launch
            val record = services.withWorkspace { it.resumeLocalAgentSession(sessionId) }
            if (isStale() || (expectedVault != null && record.base.vault != expectedVault)) {
                return@launch
            }

            val resumed = Session(record.base.vault, chosen).apply {
                id = record.base.id
                conversation = decoded.conversation
                initialMessages = decoded.apiMessages
                hasExistingTitle = !record.title.isNullOrBlank()
                outcome = "exited"
                started = false
            }
            active = resumed
            profile = chosen
            val notice = when {
                usedFallback -> AgentSessionNotice(R.string.agent_history_profile_fallback, chosen.name)
                decoded.corrupt -> AgentSessionNotice(R.string.agent_history_transcript_corrupt_notice)
                decoded.truncated -> AgentSessionNotice(R.string.agent_history_transcript_truncated_notice)
                else -> null
            }
            _state.value = AgentPanelState(
                profileId = chosen.id,
                activeSessionId = record.base.id,
                conversation = decoded.conversation,
                notice = notice,
            )
            reloadModels()
            onHistoryChanged()
            onResumed()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            if (!isStale()) report(failure)
        } finally {
            resuming = false
            lifecycleMutex.unlock()
        }
    }

    fun stop() {
        val session = active ?: return
        if (!_state.value.busy) return
        session.stopRequested = true
        val turn = session.turn
        if (turn == null) session.snapshot?.cancel()
        else control { it.cancelTurn(turn) }
    }

    fun newSession() {
        sessionGeneration += 1L
        cancelModels()
        closeActive(bumpGeneration = false)
        _state.value = _state.value.copy(
            activeSessionId = null,
            conversation = AgentConversation(), draft = "", detachedNote = null,
            busy = false, error = null, modelsEmpty = false, notice = null,
        )
    }

    fun close() {
        disposed = true
        history.cancelInFlight()
        newSession()
        scope.launch {
            modelJob?.join()
            previousClose?.join()
            scope.cancel()
        }
    }

    fun refreshModels() {
        val selected = profile ?: return
        if (modelRequest != null) {
            cancelModels()
            return
        }
        val cancellation = ApiRequestCancellation()
        modelRequest = cancellation
        _state.value = _state.value.copy(refreshing = true, error = null, modelsEmpty = false)
        modelJob = scope.launch {
            try {
                val result = inspectAgentApi(
                    selected, cancellation, { services.agentProfiles.secrets.get(selected.id).orEmpty() },
                    services.agentProfiles.models, probe = false,
                ) as AgentInspection.Models
                if (modelRequest === cancellation) _state.value = _state.value.copy(
                    modelList = result.models, modelsEmpty = result.models.isEmpty(),
                )
            } catch (failure: Exception) {
                if (modelRequest === cancellation) report(failure)
            } finally {
                if (modelRequest === cancellation) {
                    modelRequest = null
                    _state.value = _state.value.copy(refreshing = false)
                }
                cancellation.close()
            }
        }
    }

    private fun reloadModels() {
        val selected = profile ?: return
        scope.launch {
            val models = withContext(Dispatchers.IO) {
                runCatching { services.agentProfiles.models.get(selected.endpoint()) }.getOrDefault(emptyList())
            }
            if (profile == selected && !_state.value.refreshing) _state.value = _state.value.copy(modelList = models)
        }
    }

    private fun cancelModels() {
        modelRequest?.cancel()
        modelRequest = null
        _state.value = _state.value.copy(refreshing = false)
    }

    private suspend fun start(session: Session) {
        val selected = session.profile
        val review = ReviewCancellation()
        session.snapshot = review
        try {
            if (!services.agentRecovery.await()) throw AgentFailure("agent.history_failed")
            val sessionId = session.id ?: run {
                val record = try {
                    services.withWorkspace { it.beginAgentSessionWithCancellation(session.root, review) }
                } catch (failure: Exception) {
                    if (failure is CancellationException) throw failure
                    throw AgentFailure("agent.snapshot_failed")
                }
                session.id = record.id
                if (!record.usable) throw AgentFailure("agent.snapshot_failed")
                record.id
            }
            if (session.stopRequested || session.ending) throw AgentFailure("agent.cancelled")
            val options = _state.value
            val initialized = withContext(Dispatchers.IO) {
                val key = services.agentProfiles.secrets.get(selected.id).orEmpty()
                val config = ApiSessionStartConfig(
                    selected.connection(key).usingAndroidProxy(), session.root, stagingDirectory(session.root),
                    options.model ?: selected.model,
                    if (options.effortOverridden) options.effort else selected.reasoningEffort,
                    selected.temperature, selected.maxTokens, selected.maxSteps, options.mode,
                    session.initialMessages,
                )
                AgentRuntimeSource.open().use { runtime -> runtime.start(config) } to key
            }
            session.handle = initialized.first
            val secret = initialized.second
            session.redact = { if (secret.isEmpty()) it else it.replace(secret, "[redacted]") }
            if (session.stopRequested || session.ending) throw AgentFailure("agent.cancelled")
            services.withWorkspace { core ->
                val adapter = if (selected.format == ApiProviderFormat.OPEN_AI) "openai" else "anthropic"
                core.bindAgentSessionMeta(sessionId, adapter, sessionId, selected.id, null)
                core.markAgentSession(sessionId, "running", null)
            }
            session.started = true
            if (active === session) {
                _state.value = _state.value.copy(activeSessionId = sessionId)
                onHistoryChanged()
            }
        } finally {
            session.snapshot = null
            review.close()
        }
    }

    private suspend fun readTurn(session: Session, handle: ApiAgentSessionHandle) {
        var mayHaveWritten = false
        suspend fun abortTurn(outcome: String) {
            session.outcome = outcome
            session.conversation = session.conversation.finish("cancelled")
            persist(session)
            if (mayHaveWritten) onVaultWritten(session.root)
            throw AgentFailure("agent.closed")
        }
        drainAgentTurnEvents(
            pollEvent = { timeout -> withContext(Dispatchers.IO) { handle.pollEvent(timeout) } },
            queryState = { withContext(Dispatchers.IO) { handle.state() } },
            nowMs = { android.os.SystemClock.uptimeMillis() },
            isEnding = { session.ending },
            onDeltaBatch = { batch ->
                session.conversation = session.conversation.applyDeltas(batch)
                if (active === session) _state.value = _state.value.copy(conversation = session.conversation)
            },
            onImmediateEvent = { event ->
                session.conversation = session.conversation.update(event)
                if (active === session) _state.value = _state.value.copy(conversation = session.conversation)
                when (event) {
                    is ApiAgentEventInfo.ToolUpdated -> {
                        if (event.kind in writeTools && (event.status == "in_progress" || event.status == "completed")) mayHaveWritten = true
                        false
                    }
                    is ApiAgentEventInfo.Error -> {
                        if (active === session && event.code != "agent.cancelled") _state.value = _state.value.copy(error = event.code)
                        false
                    }
                    is ApiAgentEventInfo.TurnFinished -> {
                        session.outcome = if (event.status == "cancelled" || event.status == "failed") event.status else "exited"
                        persist(session)
                        if (mayHaveWritten) onVaultWritten(session.root)
                        true
                    }
                    ApiAgentEventInfo.Exited -> { abortTurn(session.outcome); true }
                    else -> false
                }
            },
            onAbnormalExit = { abortTurn(if (session.stopRequested) "cancelled" else "failed") },
        )
    }

    private suspend fun persist(session: Session) {
        val id = session.id ?: return
        try {
            val json = withContext(Dispatchers.Default) { session.conversation.transcript() }
            services.withWorkspace { it.saveAgentTranscriptBounded(id, json) }
        } catch (failure: Exception) {
            if (failure is CancellationException) throw failure
            if (active === session) _state.value = _state.value.copy(error = "agent.history_failed")
        }
    }

    private fun control(block: (ApiAgentSessionHandle) -> Unit) {
        val session = active ?: return
        val handle = session.handle ?: return
        val earlier = pendingControl
        pendingControl = scope.launch {
            try {
                earlier?.join()
                if (!session.ending) withContext(Dispatchers.IO) { block(handle) }
            } catch (failure: Exception) {
                if (active === session) report(failure)
            }
        }
    }

    private fun closeActive(finalState: String? = null, bumpGeneration: Boolean = true) {
        if (bumpGeneration) sessionGeneration += 1L
        val session = active ?: return
        val earlierClose = previousClose
        val controls = pendingControl
        pendingControl = null
        val wasBusy = _state.value.busy
        active = null
        session.ending = true
        session.snapshot?.cancel()
        previousClose = scope.launch {
            earlierClose?.join()
            // Close the Rust worker first to interrupt a blocking turn, then drain terminal events.
            session.handle?.let { withContext(Dispatchers.IO) { runCatching { it.closeSession() } } }
            val joined = withTimeoutOrNull(AGENT_CLOSING_DRAIN_MS + 2_000L) {
                session.work?.join()
                true
            } ?: false
            if (!joined) {
                session.work?.cancel()
                withTimeoutOrNull(1_000L) { session.work?.join() }
            }
            controls?.join()
            session.handle?.let { handle ->
                withContext(Dispatchers.IO) {
                    runCatching { handle.closeSession() }
                    handle.close()
                }
            }
            if (session.id != null) {
                val status = finalState ?: if (wasBusy) "cancelled" else session.outcome
                try {
                    services.withWorkspace { it.markAgentSession(checkNotNull(session.id), status, null) }
                    onHistoryChanged()
                } catch (failure: Exception) {
                    if (failure is CancellationException) throw failure
                    if (active == null && !disposed) _state.value = _state.value.copy(error = "agent.history_failed")
                }
            }
            session.redact = { it }
        }
        _state.value = _state.value.copy(busy = false, activeSessionId = null)
    }

    private fun report(failure: Exception) {
        if (failure is CancellationException) throw failure
        _state.value = _state.value.copy(error = failure.agentCode())
    }

    private class Session(val root: String, val profile: ApiAgentProfileInfo) {
        var id: String? = null
        var handle: ApiAgentSessionHandle? = null
        var snapshot: ReviewCancellation? = null
        var turn: ULong? = null
        var work: Job? = null
        var started = false
        var ending = false
        var stopRequested = false
        var outcome = "exited"
        var hasExistingTitle = false
        var initialMessages: List<ApiHistoryMessageInfo> = emptyList()
        var conversation = AgentConversation()
        var redact: (String) -> String = { it }
    }

    private companion object {
        val writeTools = setOf("create_note", "edit_note", "write_note", "move_note", "delete_note")
    }
}
