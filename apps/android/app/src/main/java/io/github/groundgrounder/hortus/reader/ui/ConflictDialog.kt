// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import io.github.groundgrounder.hortus.R
import io.github.groundgrounder.hortus.reader.model.EditState
import io.github.groundgrounder.hortus.reader.state.ReaderViewModel

@Composable
internal fun ConflictDialog(
    viewModel: ReaderViewModel,
    edit: EditState,
) {
    if (!edit.active) return
    val issue = edit.issue
    if (issue == "recovery") {
        AlertDialog(
            onDismissRequest = {},
            title = { Text(stringResource(R.string.editor_recovery_title)) },
            text = { Text(stringResource(R.string.editor_recovery_body)) },
            confirmButton = {
                TextButton(onClick = { viewModel.recoverDraft(true) }, enabled = !edit.saving) {
                    Text(stringResource(R.string.editor_recovery_restore))
                }
            },
            dismissButton = {
                TextButton(onClick = { viewModel.recoverDraft(false) }, enabled = !edit.saving) {
                    Text(stringResource(R.string.editor_recovery_discard))
                }
            },
        )
        return
    }
    if (issue != "conflict" && issue != "missing") return
    val missing = issue == "missing"
    AlertDialog(
        onDismissRequest = {},
        title = {
            Text(
                stringResource(
                    if (missing) R.string.editor_missing_title else R.string.editor_conflict_title,
                ),
            )
        },
        text = {
            Column {
                Text(
                    stringResource(
                        if (missing) R.string.editor_missing_body else R.string.editor_conflict_body,
                    ),
                )
                if (!missing) {
                    TextButton(
                        onClick = viewModel::useDiskVersion,
                        enabled = !edit.saving,
                    ) {
                        Text(stringResource(R.string.editor_use_disk))
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = viewModel::keepMine, enabled = !edit.saving) {
                Text(stringResource(R.string.editor_keep_mine))
            }
        },
        dismissButton = {
            TextButton(onClick = viewModel::saveConflictCopy, enabled = !edit.saving) {
                Text(stringResource(R.string.editor_copy_action))
            }
        },
    )
}
