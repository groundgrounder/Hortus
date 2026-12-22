// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.reader.ui

import android.view.KeyEvent as AndroidKeyEvent

internal enum class ShortcutKey { E, SLASH, K, P, F, S, ESCAPE, OTHER }

internal enum class GlobalShortcut {
    TOGGLE_EDIT,
    TOGGLE_SOURCE_MODE,
    OPEN_SEARCH,
    FIND_OR_SEARCH,
    SAVE,
    ESCAPE,
}

internal enum class EscapeTarget {
    NONE,
    SETTINGS,
    SEARCH,
    EDITOR_FIND,
    KNOWLEDGE,
    PHONE_AGENT,
}

internal fun androidKeyCodeToShortcutKey(keyCode: Int): ShortcutKey = when (keyCode) {
    AndroidKeyEvent.KEYCODE_E -> ShortcutKey.E
    AndroidKeyEvent.KEYCODE_SLASH -> ShortcutKey.SLASH
    AndroidKeyEvent.KEYCODE_K -> ShortcutKey.K
    AndroidKeyEvent.KEYCODE_P -> ShortcutKey.P
    AndroidKeyEvent.KEYCODE_F -> ShortcutKey.F
    AndroidKeyEvent.KEYCODE_S -> ShortcutKey.S
    AndroidKeyEvent.KEYCODE_ESCAPE -> ShortcutKey.ESCAPE
    else -> ShortcutKey.OTHER
}

internal fun classifyGlobalShortcut(
    key: ShortcutKey,
    isKeyDown: Boolean,
    repeatCount: Int,
    isCtrl: Boolean,
    isMeta: Boolean,
    isShift: Boolean,
    isAlt: Boolean,
    isAnyComposing: Boolean,
): GlobalShortcut? {
    if (!isKeyDown || repeatCount != 0 || isAlt) return null
    if (key == ShortcutKey.ESCAPE) {
        return if (!isCtrl && !isMeta && !isShift && !isAnyComposing) GlobalShortcut.ESCAPE else null
    }
    if ((isCtrl || isMeta) && !isShift) {
        return when (key) {
            ShortcutKey.E -> GlobalShortcut.TOGGLE_EDIT
            ShortcutKey.SLASH -> GlobalShortcut.TOGGLE_SOURCE_MODE
            ShortcutKey.K, ShortcutKey.P -> GlobalShortcut.OPEN_SEARCH
            ShortcutKey.F -> GlobalShortcut.FIND_OR_SEARCH
            ShortcutKey.S -> GlobalShortcut.SAVE
            else -> null
        }
    }
    return null
}

internal fun resolveEscapeTarget(
    settingsOpen: Boolean,
    searchOpen: Boolean,
    editing: Boolean,
    editorFindOpen: Boolean,
    knowledgeOpen: Boolean,
    phoneAgentOpen: Boolean,
    tablet: Boolean,
): EscapeTarget = when {
    settingsOpen -> EscapeTarget.SETTINGS
    searchOpen -> EscapeTarget.SEARCH
    editing && editorFindOpen -> EscapeTarget.EDITOR_FIND
    knowledgeOpen -> EscapeTarget.KNOWLEDGE
    phoneAgentOpen && !tablet -> EscapeTarget.PHONE_AGENT
    else -> EscapeTarget.NONE
}
