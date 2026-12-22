// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import android.view.KeyEvent as AndroidKeyEvent

internal enum class AgentKey { ENTER, NUMPAD_ENTER, ESCAPE, N, OTHER }

internal enum class AgentComposerAction { NONE, SEND, INSERT_NEWLINE }

internal data class AgentKeyDecision(val action: AgentComposerAction, val consume: Boolean)

internal enum class AgentPanelAction { NONE, CLOSE_HISTORY, STOP_ACTIVE, BACK_TO_NOTE, NEW_SESSION }

internal data class AgentPanelKeyDecision(val action: AgentPanelAction, val consume: Boolean)

internal fun androidKeyCodeToAgentKey(keyCode: Int): AgentKey = when (keyCode) {
    AndroidKeyEvent.KEYCODE_ENTER -> AgentKey.ENTER
    AndroidKeyEvent.KEYCODE_NUMPAD_ENTER -> AgentKey.NUMPAD_ENTER
    AndroidKeyEvent.KEYCODE_ESCAPE -> AgentKey.ESCAPE
    AndroidKeyEvent.KEYCODE_N -> AgentKey.N
    else -> AgentKey.OTHER
}

internal fun classifyAgentComposerKey(
    key: AgentKey,
    isKeyDown: Boolean,
    isComposing: Boolean,
    isShift: Boolean,
    isCtrl: Boolean,
    isMeta: Boolean,
    isAlt: Boolean,
    busy: Boolean,
    hasDraft: Boolean,
): AgentKeyDecision {
    if (!isKeyDown) return AgentKeyDecision(AgentComposerAction.NONE, consume = false)
    if (key != AgentKey.ENTER && key != AgentKey.NUMPAD_ENTER) {
        return AgentKeyDecision(AgentComposerAction.NONE, consume = false)
    }
    if (isComposing) return AgentKeyDecision(AgentComposerAction.NONE, consume = false)
    if (isShift && !isCtrl && !isMeta && !isAlt) {
        return AgentKeyDecision(AgentComposerAction.INSERT_NEWLINE, consume = true)
    }
    if ((isCtrl || isMeta) && !isShift && !isAlt) {
        return AgentKeyDecision(AgentComposerAction.INSERT_NEWLINE, consume = true)
    }
    if (!isShift && !isCtrl && !isMeta && !isAlt) {
        val action = if (!busy && hasDraft) AgentComposerAction.SEND else AgentComposerAction.NONE
        return AgentKeyDecision(action, consume = true)
    }
    return AgentKeyDecision(AgentComposerAction.NONE, consume = false)
}

internal fun classifyAgentPanelKey(
    key: AgentKey,
    isKeyDown: Boolean,
    isComposing: Boolean,
    isShift: Boolean,
    isCtrl: Boolean,
    isMeta: Boolean,
    isAlt: Boolean,
    historyOpen: Boolean,
    canStop: Boolean,
    hasBack: Boolean,
    hasProfile: Boolean,
): AgentPanelKeyDecision {
    if (!isKeyDown) return AgentPanelKeyDecision(AgentPanelAction.NONE, consume = false)
    if (key == AgentKey.ESCAPE && !isShift && !isCtrl && !isMeta && !isAlt) {
        if (isComposing) return AgentPanelKeyDecision(AgentPanelAction.NONE, consume = false)
        return when {
            historyOpen -> AgentPanelKeyDecision(AgentPanelAction.CLOSE_HISTORY, consume = true)
            canStop -> AgentPanelKeyDecision(AgentPanelAction.STOP_ACTIVE, consume = true)
            hasBack -> AgentPanelKeyDecision(AgentPanelAction.BACK_TO_NOTE, consume = true)
            else -> AgentPanelKeyDecision(AgentPanelAction.NONE, consume = false)
        }
    }
    if (key == AgentKey.N && (isCtrl || isMeta) && !isShift && !isAlt && hasProfile) {
        return AgentPanelKeyDecision(AgentPanelAction.NEW_SESSION, consume = true)
    }
    return AgentPanelKeyDecision(AgentPanelAction.NONE, consume = false)
}

internal fun insertNewlineAtRange(text: String, selectionStart: Int, selectionEnd: Int): Pair<String, Int> {
    val start = minOf(selectionStart, selectionEnd).coerceIn(0, text.length)
    val end = maxOf(selectionStart, selectionEnd).coerceIn(start, text.length)
    return text.replaceRange(start, end, "\n") to (start + 1)
}
