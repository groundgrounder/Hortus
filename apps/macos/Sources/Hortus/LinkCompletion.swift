import AppKit
import HortusCore
import SwiftUI

@MainActor
final class LinkCompletion {
    private struct Request: Equatable {
        let path: String
        let start: Int
        let query: String
        let caret: Int
        let hasCloser: Bool
        let embed: Bool

        var replacement: NSRange {
            NSRange(location: start + 2, length: caret - start - 2 + (hasCloser ? 2 : 0))
        }

        @MainActor init?(view: DiagramTextView) {
            let selection = view.selectedRange()
            let text = view.textStorage?.mutableString ?? (view.string as NSString)
            guard selection.length == 0, selection.location >= 2, selection.location <= text.length else { return nil }
            let line = text.lineRange(for: NSRange(location: selection.location, length: 0))
            let prefix = NSRange(location: line.location, length: selection.location - line.location)
            let opening = text.range(of: "[[", options: .backwards, range: prefix)
            guard opening.location != NSNotFound else { return nil }
            let query = text.substring(with: NSRange(location: NSMaxRange(opening), length: selection.location - NSMaxRange(opening)))
            guard !query.contains(where: { "[]#|".contains($0) }) else { return nil }
            path = view.representedPath
            start = opening.location
            caret = selection.location
            self.query = query
            hasCloser = caret + 2 <= text.length
                && text.substring(with: NSRange(location: caret, length: 2)) == "]]"
            embed = start > 0 && text.character(at: start - 1) == 33
        }
    }

    private final class SuggestionPanel: NSPanel {
        override var canBecomeKey: Bool { false }
        override var canBecomeMain: Bool { false }
    }

    private var panel: SuggestionPanel?
    private var rowsHost: NSHostingView<LinkCompletionRows>?
    private weak var editor: DiagramTextView?
    private var request: Request?
    private var dismissed: Request?
    private var work: Task<Void, Never>?
    private(set) var results: [LinkCompletionInfo] = []
    private(set) var selected = 0
    #if DEBUG
    private(set) var lastCompletionWindowUTF16Length = 0
    #endif
    var onScreen: Bool { panel?.isVisible == true }
    /// 只读暴露当前补全浮窗，供测试校验非激活面板属性（`canBecomeKey == false`）。
    var activePanel: NSPanel? { panel }

    func update(view: DiagramTextView, handle: VaultHandle?, edited: Bool) {
        guard view.isEditable, !view.compositionActive, !view.isStandaloneDocument, let handle, let window = view.window,
              window.firstResponder === view, view.isMarkdownDocument,
              let next = Request(view: view) else {
            close()
            return
        }
        if !edited, request?.start != next.start { close(); return }
        if next == request || next == dismissed { return }
        dismissed = nil
        request = next
        editor = view
        view.onLinkCompletionState?(true)
        work?.cancel()
        hidePanel()
        work = Task { [weak self, weak view] in
            do { try await Task.sleep(for: .milliseconds(35)) } catch { return }
            guard let self, let view, !Task.isCancelled, request == next,
                  !view.compositionActive, view.isEditable, Request(view: view) == next,
                  view.window?.firstResponder === view else { return }
            let backing: NSString = view.textStorage?.mutableString ?? (view.string as NSString)
            let globalLinkStart = max(0, next.start - (next.embed ? 1 : 0))
            let targetSpan = NSRange(
                location: globalLinkStart,
                length: max(0, next.caret - globalLinkStart)
            )
            let window = BoundedMarkdownContextWindow.extract(
                from: backing,
                targetRange: targetSpan,
                styling: view.sourceStyling,
                editingTypography: view.editingTypography,
                diagramRanges: view.blocks.map(\.range),
                mathBlockRanges: view.editingMathBlocks.map(\.paragraphRange)
            )
            let candidate = NSMutableString(string: window.text)
            let localLinkStart = window.localRange.location
            let localCaret = min(candidate.length, NSMaxRange(window.localRange))
            if !next.hasCloser {
                candidate.insert(next.query.isEmpty ? "x]]" : "]]", at: localCaret)
            } else if next.query.isEmpty {
                candidate.insert("x", at: localCaret)
            }
            let text = candidate as String
            #if DEBUG
            self.lastCompletionWindowUTF16Length = candidate.length
            #endif
            let start = UInt64(localLinkStart)
            let hits = await Task.detached {
                handle.linkCompletionsAt(text: text, linkStart: start, query: next.query, limit: 7)
            }.value
            guard !Task.isCancelled, self.request == next,
                  !view.compositionActive, view.isEditable, Request(view: view) == next,
                  view.window?.firstResponder === view else { return }
            results = hits.filter { !$0.insertTarget.contains(where: { "[]#|".contains($0) }) }
            selected = 0
            if results.isEmpty { view.onLinkCompletionState?(false) }
            else { show(in: view) }
        }
    }

    func close() {
        work?.cancel(); work = nil
        request = nil; results = []
        editor?.onLinkCompletionState?(false)
        editor = nil
        hidePanel()
        panel = nil
        rowsHost = nil
    }

    private func hidePanel() {
        if let panel {
            panel.parent?.removeChildWindow(panel)
            panel.orderOut(nil)
        }
    }

    func keyDown(_ event: NSEvent, in view: DiagramTextView) -> Bool {
        guard !view.compositionActive, request != nil,
              event.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty else { return false }
        switch event.keyCode {
        case 53:
            dismissed = request
            let visible = onScreen
            close()
            return visible
        case 125, 126:
            guard onScreen, !results.isEmpty else { return false }
            let delta = event.keyCode == 125 ? 1 : -1
            selected = (selected + delta + results.count) % results.count
            show(in: view)
            return true
        case 36, 48, 76:
            guard onScreen else { return false }
            return accept(selected, in: view)
        default: return false
        }
    }

    @discardableResult
    private func accept(_ row: Int, in view: DiagramTextView) -> Bool {
        guard let request, request == Request(view: view), results.indices.contains(row),
              view.isEditable, !view.compositionActive else { close(); return false }
        let replacement = results[row].insertTarget + "]]"
        let range = request.replacement
        close()
        view.breakUndoCoalescing()
        view.insertText(replacement, replacementRange: range)
        view.breakUndoCoalescing()
        return true
    }

    private func show(in view: DiagramTextView) {
        guard let window = view.window, let request else { return }
        let caret = view.firstRect(forCharacterRange: NSRange(location: request.caret, length: 0), actualRange: nil)
        guard !caret.isEmpty || caret.height > 0, let screen = window.screen?.visibleFrame else { return }
        let width: CGFloat = 280
        let rowHeight: CGFloat = 30
        let rowSpacing: CGFloat = 2
        let outerPadding: CGFloat = 5
        let height = CGFloat(results.count) * rowHeight
            + CGFloat(max(0, results.count - 1)) * rowSpacing
            + outerPadding * 2
        let origin = CGPoint(x: min(max(screen.minX, caret.minX), screen.maxX - width),
                             y: caret.minY - height - 4 >= screen.minY ? caret.minY - height - 4 : caret.maxY + 4)
        let rect = CGRect(origin: origin, size: CGSize(width: width, height: height))
        let popup: SuggestionPanel
        if let panel {
            popup = panel
        } else {
            popup = SuggestionPanel(contentRect: rect, styleMask: [.borderless, .nonactivatingPanel],
                                    backing: .buffered, defer: false)
            popup.isOpaque = false
            popup.backgroundColor = .clear
            popup.hasShadow = true
            popup.appearance = view.effectiveAppearance
            panel = popup
        }
        popup.appearance = view.effectiveAppearance
        let rows = LinkCompletionRows(hits: results, selected: selected) { [weak self, weak view] index in
            if let view { self?.accept(index, in: view) }
        }
        if let rowsHost {
            rowsHost.rootView = rows
        } else {
            let host = NSHostingView(rootView: rows)
            host.sizingOptions = []
            rowsHost = host
            popup.contentView = host
        }
        popup.setFrame(rect, display: true)
        InspectionWindowPolicy.orderPopup(popup, relativeTo: window)
    }
}

private struct LinkCompletionRows: View {
    let hits: [LinkCompletionInfo]
    let selected: Int
    let choose: (Int) -> Void

    var body: some View {
        let popoverShape = RoundedRectangle(cornerRadius: ChromeMetrics.popoverRadius, style: .continuous)
        VStack(spacing: 2) {
            ForEach(hits.indices, id: \.self) { index in
                let hit = hits[index]
                let isSelected = index == selected
                Button { choose(index) } label: {
                    ChromeInteractiveRow(selected: isSelected, cornerRadius: ChromeMetrics.compactRowRadius) { _ in
                        HStack(spacing: 7) {
                            Image(systemName: "doc.text")
                                .font(.system(size: 12))
                                .foregroundStyle(isSelected ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                            Text(hit.title)
                                .font(.callout.weight(isSelected ? .medium : .regular))
                                .foregroundStyle(.primary)
                                .lineLimit(1)
                            Spacer(minLength: 6)
                            if let alias = hit.matchedAlias {
                                Text(alias)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            } else if hit.path.contains("/") {
                                Text((hit.path as NSString).deletingLastPathComponent)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                        }
                        .padding(.horizontal, 8)
                        .frame(height: 30)
                    }
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isSelected ? .isSelected : [])
            }
        }
        .padding(5)
        .chromeGlassSurface(in: popoverShape, interactive: false, drawsBorder: true)
        .accessibilityLabel(L10n.string("Link suggestions"))
    }
}
