// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.model

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.AgentSessionInfo
import io.github.groundgrounder.hortus.core.ReviewDiffHunk
import io.github.groundgrounder.hortus.core.ReviewEntryDetail
import io.github.groundgrounder.hortus.core.ReviewEntryInfo
import io.github.groundgrounder.hortus.core.RollbackExpectationInfo
import io.github.groundgrounder.hortus.core.SessionReviewSummary
import io.github.groundgrounder.hortus.core.SessionRollbackReportInfo
import java.io.File

internal data class DiffLineStats(val added: Int, val removed: Int)

internal data class ChangesSessionOption(
    val session: AgentSessionInfo,
    val title: String? = null,
    val adapter: String? = null,
)

internal sealed interface PendingRestoreAction {
    val sessionId: String
    val affectedPaths: Set<String>

    data class Hunk(
        override val sessionId: String,
        val path: String,
        val oldPath: String?,
        val expectation: RollbackExpectationInfo,
        val hunkIndex: Int,
        val hunk: ReviewDiffHunk,
        override val affectedPaths: Set<String>,
    ) : PendingRestoreAction

    data class Entry(
        override val sessionId: String,
        val expectation: RollbackExpectationInfo,
        override val affectedPaths: Set<String>,
    ) : PendingRestoreAction

    data class Session(
        override val sessionId: String,
        val expectations: List<RollbackExpectationInfo>,
        override val affectedPaths: Set<String>,
    ) : PendingRestoreAction
}

internal data class ChangesFeedback(
    val message: String,
    val isError: Boolean = false,
    val details: List<String> = emptyList(),
)

internal data class ChangesState(
    val sessions: List<ChangesSessionOption> = emptyList(),
    val selectedSessionId: String? = null,
    val summary: SessionReviewSummary? = null,
    val selectedEntryId: String? = null,
    val detail: ReviewEntryDetail? = null,
    val lineStats: Map<String, DiffLineStats> = emptyMap(),
    val loadingSessions: Boolean = false,
    val loadingSummary: Boolean = false,
    val loadingDetail: Boolean = false,
    val restoring: Boolean = false,
    val errorCode: String? = null,
    val feedback: ChangesFeedback? = null,
    val pendingRestore: PendingRestoreAction? = null,
    val lastReport: SessionRollbackReportInfo? = null,
) {
    val selectedOption: ChangesSessionOption?
        get() = sessions.firstOrNull { it.session.id == selectedSessionId }

    val selectedSession: AgentSessionInfo?
        get() = selectedOption?.session

    val selectedEntry: ReviewEntryInfo?
        get() = summary?.entries?.firstOrNull { it.id == selectedEntryId }

    val sessionActive: Boolean
        get() = isSessionActiveState(selectedSession?.state)

    val canRestoreAll: Boolean
        get() = canRestoreSessionAll(
            hasEntries = summary?.entries?.isNotEmpty() == true,
            sessionState = selectedSession?.state,
            sessionUsable = selectedSession?.usable == true,
            restoring = restoring,
            loadingSummary = loadingSummary,
        )

    val canRestoreSelectedEntry: Boolean
        get() = canRestoreEntry(
            hasEntry = selectedEntry != null,
            sessionState = selectedSession?.state,
            sessionUsable = selectedSession?.usable == true,
            restoring = restoring,
        )

    val canRestoreCurrentHunks: Boolean
        get() = canRestoreHunks(
            entry = selectedEntry,
            detail = detail,
            sessionState = selectedSession?.state,
            restoring = restoring,
        )
}

internal fun isSessionActiveState(state: String?): Boolean =
    state == "running" || state == "preparing"

internal fun canRestoreSessionAll(
    hasEntries: Boolean,
    sessionState: String?,
    sessionUsable: Boolean,
    restoring: Boolean,
    loadingSummary: Boolean,
): Boolean = hasEntries && !isSessionActiveState(sessionState) && sessionUsable && !restoring && !loadingSummary

internal fun canRestoreEntry(
    hasEntry: Boolean,
    sessionState: String?,
    sessionUsable: Boolean,
    restoring: Boolean,
): Boolean = hasEntry && !isSessionActiveState(sessionState) && sessionUsable && !restoring

internal fun canRestoreHunks(
    entry: ReviewEntryInfo?,
    detail: ReviewEntryDetail?,
    sessionState: String?,
    restoring: Boolean,
): Boolean {
    if (entry == null || detail == null || detail.entry.id != entry.id) return false
    if (isSessionActiveState(sessionState) || restoring) return false
    return detail.text && !detail.binary && !detail.large && detail.hunks.isNotEmpty() &&
        entry.change != "type_changed" && entry.after?.kind == "file"
}

internal fun buildRollbackExpectation(entry: ReviewEntryInfo): RollbackExpectationInfo =
    RollbackExpectationInfo(
        path = entry.id,
        oldPath = entry.oldPath,
        newPath = entry.newPath,
        change = entry.change,
        expectedBefore = entry.beforeDigest,
        expectedAfter = entry.afterDigest,
    )

internal fun affectedPathsForEntry(entry: ReviewEntryInfo): Set<String> = buildSet {
    add(entry.id)
    entry.oldPath?.let(::add)
    entry.newPath?.let(::add)
}

internal fun computeDiffLineStats(hunks: List<ReviewDiffHunk>): DiffLineStats {
    var added = 0
    var removed = 0
    for (hunk in hunks) {
        for (line in hunk.lines) {
            when (line.kind) {
                "added" -> added++
                "removed" -> removed++
            }
        }
    }
    return DiffLineStats(added, removed)
}

internal fun entryLineStatsKey(sessionId: String, entry: ReviewEntryInfo): String =
    "$sessionId|${entry.id}|${entry.afterDigest.orEmpty()}"

/**
 * 为共享存储库与私有存储库选取同卷、库外、可写的回滚暂存目录。
 * 共享存储库（非 Android/data 与 dataDir）优先使用库父目录 `root.parentFile`，
 * 避免跨存储视图 rename 触发 EXDEV。
 */
internal fun selectRollbackStagingDirectory(
    vault: File,
    externalFilesDirs: List<File>,
    dataDir: File,
    externalCacheDirs: List<File>,
    internalCacheDir: File,
    internalFilesDir: File,
    deviceOf: (File) -> Long?,
    canWrite: (File) -> Boolean,
): File? {
    val root = runCatching { vault.canonicalFile }.getOrElse { vault }
    val rootPath = root.toPath()
    val rootDevice = deviceOf(root) ?: return null

    fun eligible(candidate: File?): Boolean {
        if (candidate == null) return false
        val canonical = runCatching { candidate.canonicalFile }.getOrElse { return false }
        if (canonical.toPath().startsWith(rootPath)) return false
        if (!canWrite(canonical)) return false
        return deviceOf(canonical) == rootDevice
    }

    for (externalFiles in externalFilesDirs) {
        val canonical = runCatching { externalFiles.canonicalFile }.getOrElse { continue }
        if (rootPath.startsWith(canonical.toPath())) {
            val preferred = if (rootPath == canonical.toPath()) canonical.parentFile else canonical
            return listOfNotNull(preferred, root.parentFile).firstOrNull(::eligible)
                ?.let { file -> runCatching { file.canonicalFile }.getOrElse { file } }
        }
    }

    val canonicalData = runCatching { dataDir.canonicalFile }.getOrElse { dataDir }
    if (rootPath.startsWith(canonicalData.toPath())) {
        return listOfNotNull(internalCacheDir, internalFilesDir, root.parentFile)
            .firstOrNull(::eligible)
            ?.let { file -> runCatching { file.canonicalFile }.getOrElse { file } }
    }

    // Shared storage (/storage/emulated/0/...): prefer vault parent first to avoid EXDEV.
    val sharedCandidates = buildList {
        root.parentFile?.let(::add)
        addAll(externalCacheDirs)
        add(internalCacheDir)
    }
    return sharedCandidates.firstOrNull(::eligible)
        ?.let { file -> runCatching { file.canonicalFile }.getOrElse { file } }
}

internal data class RollbackOutcomeSummary(
    val revertedCount: Int,
    val staleCount: Int,
    val failedCount: Int,
    val hasErrors: Boolean,
    val stalePaths: List<String>,
    val failureDetails: List<Pair<String, String>>,
)

internal fun summarizeSessionRollback(report: SessionRollbackReportInfo): RollbackOutcomeSummary =
    RollbackOutcomeSummary(
        revertedCount = report.revertedPaths.size,
        staleCount = report.skippedStale.size,
        failedCount = report.failed.size,
        hasErrors = report.failed.isNotEmpty() || report.skippedStale.isNotEmpty(),
        stalePaths = report.skippedStale.map { it.path },
        failureDetails = report.failed.map { it.path to it.reason },
    )

internal fun isReviewStaleError(code: String): Boolean = code == "history.review_stale"

internal fun changesChangeLabel(change: String): Int = when (change) {
    "added" -> R.string.changes_status_added
    "modified" -> R.string.changes_status_modified
    "deleted" -> R.string.changes_status_deleted
    "renamed" -> R.string.changes_status_renamed
    "type_changed" -> R.string.changes_status_type_changed
    else -> R.string.changes_status_modified
}

internal fun changesKindLabel(kind: String): Int = when (kind) {
    "file" -> R.string.changes_kind_file
    "directory" -> R.string.changes_kind_directory
    "symlink" -> R.string.changes_kind_symlink
    else -> R.string.changes_kind_other
}

internal fun changesErrorLabel(code: String): Int = when (code) {
    "history.review_stale" -> R.string.changes_error_stale
    "history.session_active" -> R.string.changes_error_session_active
    "history.session_unusable", "history.incomplete_session" -> R.string.history_error_incomplete_session
    "history.session_missing", "history.invalid_session" -> R.string.history_error_session_missing
    "history.hunk_unsupported", "history.hunk_invalid" -> R.string.changes_error_block_unsupported
    "history.directory_not_empty" -> R.string.changes_error_directory_not_empty
    "history.target_exists" -> R.string.changes_error_target_exists
    "history.temporary_unavailable", "agent.staging_failed" -> R.string.agent_error_staging
    "history.snapshot_corrupt" -> R.string.history_error_snapshot_corrupt
    "history.entry_missing" -> R.string.changes_error_entry_missing
    "history.unsupported_entry" -> R.string.changes_error_unsupported_entry
    "changes.unsaved_edits" -> R.string.changes_error_unsaved_edits
    else -> R.string.changes_error_generic
}
