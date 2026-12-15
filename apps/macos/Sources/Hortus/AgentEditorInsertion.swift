import AppKit
import Foundation
import HortusApple

/// 将 Agent 助手回复的原始完整 Markdown 原子写入当前活动笔记光标处（或替换选区），
/// 完备覆盖只读/锁定/恢复冲突/`.mmd`/IME 组合/专注态/阅读态切态/表格原位格内编辑守卫，
/// 并确保单次原生 `⌘Z`（`undoManager?.undo()`）完整还原插入前正文。
extension Workspace {
    private static func isDocumentLockedForAgentInsert(_ document: NoteDocument) -> Bool {
        document.readOnlyReason != nil
            || document.issue == .recovery
            || document.knowledgeRenameLocked
            || document.externalFormatLocked
    }

    private static func isIMEComposingForAgentInsert(_ document: NoteDocument, view: DiagramTextView?) -> Bool {
        document.marked
            || view?.hasMarkedText() == true
            || view?.compositionActive == true
    }

    /// 夹紧选区至合法 UTF-16 范围，且零宽光标绝不落入 UTF-16 代理对低半部。
    nonisolated static func clampedInsertRange(_ raw: NSRange, in text: NSString) -> NSRange {
        let limit = text.length
        guard raw.location != NSNotFound else {
            return NSRange(location: limit, length: 0)
        }
        var location = min(max(0, raw.location), limit)
        let length = min(max(0, raw.length), max(0, limit - location))
        if length == 0, location > 0, location < limit {
            let unit = text.character(at: location)
            if unit >= 0xDC00 && unit <= 0xDFFF {
                location -= 1
            }
        }
        return NSRange(location: location, length: length)
    }

    @discardableResult
    func insertAgentReplyAtCursor(_ markdown: String) async -> Bool {
        guard !markdown.isEmpty else { return false }

        guard let tab = current else {
            showKnowledgeMessage(L10n.string("Open a note first"))
            return false
        }
        guard !tab.loading, let document = tab.document else {
            showKnowledgeMessage(L10n.string("Current note is still loading"))
            return false
        }
        if document.isMermaid {
            showKnowledgeMessage(L10n.string("Cannot insert text into a diagram file"))
            return false
        }
        if Self.isDocumentLockedForAgentInsert(document) {
            showKnowledgeMessage(L10n.string("Current note cannot be edited right now"))
            return false
        }
        if Self.isIMEComposingForAgentInsert(document, view: document.mountedTextView) {
            showKnowledgeMessage(L10n.string("Finish input composition before inserting"))
            return false
        }

        if focusSession != nil {
            exitFocus(restore: false)
        }

        // 若处于阅读态则先统一走 `toggleCurrentView()` 切入编辑态，并有界等待编辑表面就绪（上限 ~1.5 s）。
        if document.reading {
            await toggleCurrentView()
            let ready = await waitForEditableSurface(of: document, timeoutMilliseconds: 1500)
            guard ready else {
                if current?.document === document {
                    if Self.isIMEComposingForAgentInsert(document, view: document.mountedTextView) {
                        showKnowledgeMessage(L10n.string("Finish input composition before inserting"))
                    } else {
                        showKnowledgeMessage(L10n.string("Current note cannot be edited right now"))
                    }
                }
                return false
            }
        }

        guard current?.document === document,
              !document.isMermaid,
              !Self.isDocumentLockedForAgentInsert(document),
              let view = document.mountedTextView,
              !view.isReading else {
            showKnowledgeMessage(L10n.string("Current note cannot be edited right now"))
            return false
        }

        // 若编辑器内存在活动的表格原位编辑器，先提交格内草稿并退出表格编辑态，再等待系统结束表格提交的撤销组。
        if view.tableEditor.isActive {
            _ = document.commitPendingTableDraft(finishComposition: true)
            guard !document.hasUncommittedTableDraft, !view.tableEditor.isComposing else {
                showKnowledgeMessage(L10n.string("Current note cannot be edited right now"))
                return false
            }
            let afterTable = view.tableEditor.session.map { NSMaxRange($0.fullRange) }
            view.tableEditor.endSession(commit: false, moveCaretTo: afterTable, restoreFocus: true)
            guard !view.tableEditor.isActive else {
                showKnowledgeMessage(L10n.string("Current note cannot be edited right now"))
                return false
            }
            await waitForUndoGroupBoundary(of: view.undoManager)
        } else if let undoManager = view.undoManager,
                  undoManager.groupsByEvent,
                  undoManager.groupingLevel > 0 {
            await waitForUndoGroupBoundary(of: undoManager)
        }

        guard current?.document === document,
              !Self.isDocumentLockedForAgentInsert(document),
              !Self.isIMEComposingForAgentInsert(document, view: view),
              view.isEditable,
              !view.isReading else {
            if Self.isIMEComposingForAgentInsert(document, view: view) {
                showKnowledgeMessage(L10n.string("Finish input composition before inserting"))
            } else {
                showKnowledgeMessage(L10n.string("Current note cannot be edited right now"))
            }
            return false
        }

        let currentText = (view.textStorage?.string ?? view.string) as NSString
        let clampedRange = Self.clampedInsertRange(view.selectedRange(), in: currentText)

        view.editingCoordinator?.userDidInteract()
        performAtomicUndoableInsert(markdown, into: view, replacementRange: clampedRange)
        view.window?.makeFirstResponder(view)
        view.scrollRangeToVisible(view.selectedRange())
        UndoMenuState.scheduleRefresh()
        return true
    }

    private func waitForEditableSurface(
        of document: NoteDocument,
        timeoutMilliseconds: Int
    ) async -> Bool {
        let attempts = max(1, timeoutMilliseconds / 10)
        for _ in 0..<attempts {
            guard current?.document === document else { return false }
            guard !document.isMermaid, !Self.isDocumentLockedForAgentInsert(document) else { return false }
            guard !Self.isIMEComposingForAgentInsert(document, view: document.mountedTextView) else { return false }
            if !document.reading,
               let view = document.mountedTextView,
               !view.isReading,
               view.isEditable {
                return true
            }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return current?.document === document
            && !document.reading
            && !Self.isDocumentLockedForAgentInsert(document)
            && !Self.isIMEComposingForAgentInsert(document, view: document.mountedTextView)
            && document.mountedTextView?.isReading == false
            && document.mountedTextView?.isEditable == true
    }

    /// 等待 `NSUndoManager` 的自动事件撤销组在当前 RunLoop 轮次自然关闭，绝不手动跨层调用 `endUndoGrouping()`。
    private func waitForUndoGroupBoundary(of undoManager: UndoManager?) async {
        guard let undoManager, undoManager.groupsByEvent else { return }
        for _ in 0..<10 {
            if undoManager.groupingLevel == 0 { return }
            try? await Task.sleep(for: .milliseconds(5))
        }
    }

    /// 以原生 `breakUndoCoalescing()` + `insertText(_:replacementRange:)` + `breakUndoCoalescing()` 执行原子插入，
    /// 确保单次原生 `⌘Z` 完整还原整段插入且不破坏 Foundation `groupsByEvent` 撤销组不变量。
    private func performAtomicUndoableInsert(
        _ markdown: String,
        into view: DiagramTextView,
        replacementRange: NSRange
    ) {
        if let undoManager = view.undoManager, !undoManager.groupsByEvent {
            undoManager.beginUndoGrouping()
            view.breakUndoCoalescing()
            view.insertText(markdown, replacementRange: replacementRange)
            view.breakUndoCoalescing()
            undoManager.setActionName(L10n.string("Insert at Cursor"))
            undoManager.endUndoGrouping()
        } else {
            view.breakUndoCoalescing()
            view.insertText(markdown, replacementRange: replacementRange)
            view.breakUndoCoalescing()
            view.undoManager?.setActionName(L10n.string("Insert at Cursor"))
        }
    }
}
