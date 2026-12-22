// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader

import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.core.ReviewDiffHunk
import io.github.groundgrounder.hortus.core.ReviewDiffLine
import io.github.groundgrounder.hortus.core.ReviewEntryDetail
import io.github.groundgrounder.hortus.core.ReviewEntryInfo
import io.github.groundgrounder.hortus.core.ReviewMetadata
import io.github.groundgrounder.hortus.core.RollbackFailureInfo
import io.github.groundgrounder.hortus.core.SessionRollbackReportInfo
import io.github.groundgrounder.hortus.reader.model.DiffLineStats
import io.github.groundgrounder.hortus.reader.model.affectedPathsForEntry
import io.github.groundgrounder.hortus.reader.model.buildRollbackExpectation
import io.github.groundgrounder.hortus.reader.model.canRestoreEntry
import io.github.groundgrounder.hortus.reader.model.canRestoreHunks
import io.github.groundgrounder.hortus.reader.model.canRestoreSessionAll
import io.github.groundgrounder.hortus.reader.model.changesErrorLabel
import io.github.groundgrounder.hortus.reader.model.computeDiffLineStats
import io.github.groundgrounder.hortus.reader.model.entryLineStatsKey
import io.github.groundgrounder.hortus.reader.model.isReviewStaleError
import io.github.groundgrounder.hortus.reader.model.isSessionActiveState
import io.github.groundgrounder.hortus.reader.model.selectRollbackStagingDirectory
import io.github.groundgrounder.hortus.reader.model.summarizeSessionRollback
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ChangesModelTest {
    @get:Rule val temp = TemporaryFolder()

    @Test
    fun stagingDirectoryPrefersVaultParentForSharedStorage() {
        val sharedRoot = temp.newFolder("shared")
        val vault = File(sharedRoot, "MyVault").apply { mkdirs() }
        val extFiles = temp.newFolder("extFiles")
        val dataDir = temp.newFolder("data")
        val extCache = temp.newFolder("extCache")
        val internalCache = File(dataDir, "cache").apply { mkdirs() }
        val internalFiles = File(dataDir, "files").apply { mkdirs() }

        val chosen = selectRollbackStagingDirectory(
            vault = vault,
            externalFilesDirs = listOf(extFiles),
            dataDir = dataDir,
            externalCacheDirs = listOf(extCache),
            internalCacheDir = internalCache,
            internalFilesDir = internalFiles,
            deviceOf = { 42L },
            canWrite = { true },
        )
        assertEquals(sharedRoot.canonicalFile, chosen)

        // Falls back to external cache if parent is not writable.
        val fallback = selectRollbackStagingDirectory(
            vault = vault,
            externalFilesDirs = listOf(extFiles),
            dataDir = dataDir,
            externalCacheDirs = listOf(extCache),
            internalCacheDir = internalCache,
            internalFilesDir = internalFiles,
            deviceOf = { 42L },
            canWrite = { it.canonicalFile != sharedRoot.canonicalFile },
        )
        assertEquals(extCache.canonicalFile, fallback)

        // App external files vault uses extFiles (outside the vault subdir).
        val appVault = File(extFiles, "PrivateVault").apply { mkdirs() }
        val appStaging = selectRollbackStagingDirectory(
            vault = appVault,
            externalFilesDirs = listOf(extFiles),
            dataDir = dataDir,
            externalCacheDirs = listOf(extCache),
            internalCacheDir = internalCache,
            internalFilesDir = internalFiles,
            deviceOf = { 99L },
            canWrite = { true },
        )
        assertEquals(extFiles.canonicalFile, appStaging)

        // Cross-device candidates are rejected rather than risking EXDEV.
        val rejected = selectRollbackStagingDirectory(
            vault = vault,
            externalFilesDirs = listOf(extFiles),
            dataDir = dataDir,
            externalCacheDirs = listOf(extCache),
            internalCacheDir = internalCache,
            internalFilesDir = internalFiles,
            deviceOf = { if (it.canonicalFile == vault.canonicalFile) 1L else 2L },
            canWrite = { true },
        )
        assertNull(rejected)
    }

    @Test
    fun restoreGuardsBlockActiveUnusableAndNonTextEntries() {
        val fileMeta = ReviewMetadata("file", 10uL, 0x1a4u, null, null)
        val entry = ReviewEntryInfo(
            id = "a.md",
            oldPath = "old.md",
            newPath = "a.md",
            change = "renamed",
            before = fileMeta,
            after = fileMeta,
            text = true,
            contentIdentical = false,
            beforeDigest = "sha-before",
            afterDigest = "sha-after",
        )
        val hunk = ReviewDiffHunk(
            oldStart = 1u,
            oldCount = 2u,
            newStart = 1u,
            newCount = 2u,
            lines = listOf(
                ReviewDiffLine("context", 1u, 1u, "keep"),
                ReviewDiffLine("removed", 2u, null, "old"),
                ReviewDiffLine("added", null, 2u, "new"),
                ReviewDiffLine("added", null, 3u, "extra"),
            ),
        )
        val detail = ReviewEntryDetail(
            entry = entry,
            text = true,
            binary = false,
            large = false,
            contentIdentical = false,
            oldNoFinalNewline = false,
            newNoFinalNewline = false,
            lineEndingsChanged = false,
            hunks = listOf(hunk),
        )

        assertTrue(isSessionActiveState("running"))
        assertTrue(isSessionActiveState("preparing"))
        assertFalse(isSessionActiveState("exited"))
        assertFalse(canRestoreSessionAll(true, "running", true, false, false))
        assertFalse(canRestoreSessionAll(true, "exited", false, false, false))
        assertFalse(canRestoreSessionAll(false, "exited", true, false, false))
        assertTrue(canRestoreSessionAll(true, "exited", true, false, false))
        assertFalse(canRestoreEntry(true, "preparing", true, false))
        assertTrue(canRestoreEntry(true, "exited", true, false))

        assertTrue(canRestoreHunks(entry, detail, "exited", false))
        assertFalse(canRestoreHunks(entry, detail, "running", false))
        assertFalse(canRestoreHunks(entry, detail, "exited", true))
        assertFalse(canRestoreHunks(entry, detail.copy(binary = true), "exited", false))
        assertFalse(canRestoreHunks(entry, detail.copy(large = true), "exited", false))
        assertFalse(canRestoreHunks(entry, detail.copy(hunks = emptyList()), "exited", false))
        assertFalse(canRestoreHunks(entry.copy(change = "type_changed"), detail, "exited", false))
        assertFalse(canRestoreHunks(entry.copy(after = fileMeta.copy(kind = "directory")), detail, "exited", false))

        assertEquals(DiffLineStats(added = 2, removed = 1), computeDiffLineStats(listOf(hunk)))
        assertEquals(setOf("a.md", "old.md"), affectedPathsForEntry(entry))
        assertEquals("s1|a.md|sha-after", entryLineStatsKey("s1", entry))
        val exp = buildRollbackExpectation(entry)
        assertEquals("a.md", exp.path)
        assertEquals("old.md", exp.oldPath)
        assertEquals("sha-before", exp.expectedBefore)
        assertEquals("sha-after", exp.expectedAfter)
    }

    @Test
    fun rollbackReportAndReviewStaleErrorsPreserveEveryFailure() {
        val ok = summarizeSessionRollback(
            SessionRollbackReportInfo(listOf("a.md", "b.md"), emptyList(), emptyList()),
        )
        assertEquals(2, ok.revertedCount)
        assertEquals(0, ok.staleCount)
        assertEquals(0, ok.failedCount)
        assertFalse(ok.hasErrors)

        val partial = summarizeSessionRollback(
            SessionRollbackReportInfo(
                revertedPaths = listOf("a.md"),
                skippedStale = listOf(RollbackFailureInfo("b.md", "modified", "history.review_stale")),
                failed = listOf(RollbackFailureInfo("dir", "deleted", "history.directory_not_empty")),
            ),
        )
        assertEquals(1, partial.revertedCount)
        assertEquals(1, partial.staleCount)
        assertEquals(1, partial.failedCount)
        assertTrue(partial.hasErrors)
        assertEquals(listOf("b.md"), partial.stalePaths)
        assertEquals(listOf("dir" to "history.directory_not_empty"), partial.failureDetails)

        assertTrue(isReviewStaleError("history.review_stale"))
        assertFalse(isReviewStaleError("history.session_active"))
        assertEquals(R.string.changes_error_stale, changesErrorLabel("history.review_stale"))
        assertEquals(R.string.changes_error_directory_not_empty, changesErrorLabel("history.directory_not_empty"))
        assertEquals(R.string.changes_error_unsaved_edits, changesErrorLabel("changes.unsaved_edits"))
        assertEquals(R.string.changes_error_generic, changesErrorLabel("unexpected.code"))
    }
}
