import AppKit

/// 查找命令的唯一入口：优先路由至焦点分栏（或活跃单文件窗）的挂载正文视图，避免点击标签切焦后误找旧分栏。
@MainActor
enum EditorFind {
    static func targetTextView(
        in workspace: Workspace? = nil,
        standalone: StandaloneDocumentController? = nil,
        application: ApplicationWorkspace? = nil
    ) -> DiagramTextView? {
        if let standalone {
            return standalone.focusSession == nil ? standalone.document.mountedTextView : nil
        }
        if let workspace {
            return workspace.focusSession == nil ? workspace.current?.document?.mountedTextView : nil
        }
        let app = application ?? (NSApp?.delegate as? AppDelegate)?.application
        if let activeStandalone = app?.activeStandalone {
            return activeStandalone.focusSession == nil ? activeStandalone.document.mountedTextView : nil
        }
        if let activeWorkspace = app?.active?.workspace {
            return activeWorkspace.focusSession == nil ? activeWorkspace.current?.document?.mountedTextView : nil
        }
        return nil
    }

    static func perform(
        _ action: NSTextFinder.Action,
        in workspace: Workspace? = nil,
        standalone: StandaloneDocumentController? = nil,
        application: ApplicationWorkspace? = nil
    ) {
        let item = NSMenuItem()
        item.tag = action.rawValue
        if let target = targetTextView(in: workspace, standalone: standalone, application: application) {
            target.performFindPanelAction(item)
            return
        }
        NSApp.sendAction(#selector(NSTextView.performFindPanelAction(_:)), to: nil, from: item)
    }
}

/// 编辑辅助只生成一次原生文本替换，撤销、选择和输入法仍由 NSTextView 管理。
@MainActor
final class EditorActions {
    private let list = try! NSRegularExpression(pattern: #"^([ \t]*)([-+*]|[0-9]+[.)])([ \t]+)(\[[ xX]\](?:[ \t]+|$))?(.*)$"#)
    private func item(in view: DiagramTextView, at position: Int) -> (NSString, NSRange, NSTextCheckingResult)? {
        guard !view.isPlainTextDocument, !view.compositionActive,
              let storage = view.textStorage, position <= storage.length else { return nil }
        if storage.length > 0, let mask = view.sourceStyling?.mask(at: min(position, storage.length - 1)),
           mask & (16 | 65536) != 0 { return nil }
        let source = storage.string as NSString
        let range = source.lineRange(for: NSRange(location: position, length: 0))
        let line = source.substring(with: range).trimmingCharacters(in: .newlines) as NSString
        guard let match = list.firstMatch(in: line as String, range: NSRange(location: 0, length: line.length)) else { return nil }
        return (line, range, match)
    }
    func newline(in view: DiagramTextView) -> Bool {
        guard view.isEditable else { return false }
        if codeBlockNewline(in: view) { return true }
        let selection = view.selectedRange()
        guard selection.length == 0, let (line, range, match) = item(in: view, at: selection.location),
              selection.location == range.location + line.length else { return false }
        let indent = line.substring(with: match.range(at: 1))
        let marker = line.substring(with: match.range(at: 2))
        let spacing = line.substring(with: match.range(at: 3))
        let task = match.range(at: 4).location != NSNotFound
        let body = line.substring(with: match.range(at: 5))
        if body.trimmingCharacters(in: .whitespaces).isEmpty {
            replace(view, range: NSRange(location: range.location, length: line.length), text: "")
        } else {
            let next: String
            if task { next = "- [ ] " }
            else if let number = UInt64(marker.dropLast()), number < UInt64.max { next = "\(number + 1)\(marker.suffix(1))" + spacing }
            else { next = marker + spacing }
            replace(view, range: selection, text: "\n" + indent + next)
        }
        return true
    }

    private func codeBlockNewline(in view: DiagramTextView) -> Bool {
        guard !view.compositionActive, view.isEditable, let storage = view.textStorage else { return false }
        let selection = view.selectedRange()
        guard let code = view.enclosingCodeBlockBody(for: selection) else { return false }
        let source = storage.string as NSString
        guard selection.location >= code.bodyRange.location,
              NSMaxRange(selection) <= code.closingLine.location,
              NSMaxRange(selection) <= source.length else { return false }
        let lineRange = source.lineRange(for: NSRange(location: selection.location, length: 0))
        let lineStart = max(lineRange.location, code.bodyRange.location)
        let scanLimit = min(selection.location, NSMaxRange(lineRange))
        var indentEnd = lineStart
        while indentEnd < scanLimit {
            let unit = source.character(at: indentEnd)
            if unit == 0x20 || unit == 0x09 { indentEnd += 1 } else { break }
        }
        let indent = indentEnd > lineStart
            ? source.substring(with: NSRange(location: lineStart, length: indentEnd - lineStart))
            : ""
        replace(view, range: selection, text: "\n" + indent)
        return true
    }

    private func codeBlockIndent(in view: DiagramTextView, backwards: Bool) -> Bool {
        guard !view.compositionActive, view.isEditable, let storage = view.textStorage else { return false }
        let selection = view.selectedRange()
        guard let code = view.enclosingCodeBlockBody(for: selection) else { return false }
        let source = storage.string as NSString
        guard selection.location >= code.bodyRange.location,
              NSMaxRange(selection) <= code.closingLine.location,
              NSMaxRange(selection) <= source.length else { return false }

        // 单光标 Tab 直接插入 4 空格；多行选区 Tab 与所有 Shift+Tab 按行批量缩进/反缩进。
        if !backwards {
            let isMultiline = selection.length > 0
                && source.substring(with: selection).contains("\n")
            if !isMultiline {
                replace(view, range: selection, text: "    ")
                return true
            }
        }

        var range = source.lineRange(for: selection)
        if selection.length > 0, NSMaxRange(selection) < NSMaxRange(range),
           NSMaxRange(selection) > range.location, source.character(at: NSMaxRange(selection) - 1) == 0x0A {
            range = source.lineRange(for: NSRange(location: selection.location, length: selection.length - 1))
        }
        // 严格收窄到代码正文范围内，绝不触碰开/闭围栏行。
        let clampedStart = max(range.location, code.bodyRange.location)
        let clampedEnd = min(NSMaxRange(range), code.closingLine.location)
        guard clampedEnd >= clampedStart else { return true }
        range = NSRange(location: clampedStart, length: clampedEnd - clampedStart)

        let original = source.substring(with: range)
        let origLines = original.components(separatedBy: "\n")
        var lines = origLines
        let skipTrailingEmpty = lines.count > 1 && lines.last?.isEmpty == true
        for i in lines.indices where !(skipTrailingEmpty && i == lines.count - 1) {
            if backwards {
                if lines[i].hasPrefix("\t") {
                    lines[i].removeFirst()
                } else {
                    let count = min(4, lines[i].prefix(while: { $0 == " " }).count)
                    lines[i].removeFirst(count)
                }
            } else {
                lines[i] = "    " + lines[i]
            }
        }
        let replacement = lines.joined(separator: "\n")
        guard replacement != original else { return true }
        replace(view, range: range, text: replacement)
        if selection.length == 0 {
            let firstDelta = (lines[0] as NSString).length - (origLines[0] as NSString).length
            view.setSelectedRange(NSRange(location: max(range.location, selection.location + firstDelta), length: 0))
        } else {
            let repLen = (replacement as NSString).length
            let finalLen = skipTrailingEmpty ? max(0, repLen - 1) : repLen
            view.setSelectedRange(NSRange(location: range.location, length: finalLen))
        }
        return true
    }

    func indent(in view: DiagramTextView, backwards: Bool) -> Bool {
        guard view.isEditable else { return false }
        if codeBlockIndent(in: view, backwards: backwards) { return true }
        let selection = view.selectedRange()
        guard item(in: view, at: selection.location) != nil, let storage = view.textStorage else { return false }
        let source = storage.string as NSString
        var range = source.lineRange(for: selection)
        if selection.length > 0, NSMaxRange(selection) < NSMaxRange(range),
           NSMaxRange(selection) > range.location, source.character(at: NSMaxRange(selection) - 1) == 10 {
            range = source.lineRange(for: NSRange(location: selection.location, length: selection.length - 1))
        }
        let original = source.substring(with: range)
        var lines = original.components(separatedBy: "\n")
        for i in lines.indices where !(i == lines.count - 1 && lines[i].isEmpty) {
            if backwards {
                if lines[i].hasPrefix("\t") { lines[i].removeFirst() }
                else { let n = min(4, lines[i].prefix(while: { $0 == " " }).count); lines[i].removeFirst(n) }
            } else { lines[i] = "    " + lines[i] }
        }
        let replacement = lines.joined(separator: "\n")
        guard replacement != original else { return true }
        replace(view, range: range, text: replacement)
        if selection.length == 0 {
            let firstDelta = (lines[0] as NSString).length - (original.components(separatedBy: "\n")[0] as NSString).length
            view.setSelectedRange(NSRange(location: max(range.location, selection.location + firstDelta), length: 0))
        } else { view.setSelectedRange(NSRange(location: range.location, length: (replacement as NSString).length)) }
        return true
    }
    @discardableResult
    func toggleTask(in view: DiagramTextView, at position: Int? = nil) -> Bool {
        guard view.isEditable else { return false }
        let selection = view.selectedRange()
        guard let (line, range, match) = item(in: view, at: position ?? selection.location), match.range(at: 4).location != NSNotFound else { return false }
        let check = range.location + match.range(at: 4).location + 1
        let checked = line.character(at: match.range(at: 4).location + 1) != 32
        replace(view, range: NSRange(location: check, length: 1), text: checked ? " " : "x")
        view.setSelectedRange(selection)
        return true
    }
    func clickTask(in view: DiagramTextView, event: NSEvent) -> Bool {
        guard view.isEditable, let window = view.window, let storage = view.textStorage else { return false }
        let point = view.convert(event.locationInWindow, from: nil)
        let screenPoint = window.convertPoint(toScreen: event.locationInWindow)
        var candidates: [Int] = []
        if let manager = view.textLayoutManager, let content = manager.textContentManager {
            let local = CGPoint(x: point.x - view.textContainerInset.width, y: point.y - view.textContainerInset.height)
            if let fragment = manager.textLayoutFragment(for: local)
                ?? manager.textLayoutFragment(for: CGPoint(x: 5, y: local.y)),
               let loc = fragment.textElement?.elementRange?.location {
                let offset = content.offset(from: content.documentRange.location, to: loc)
                if offset >= 0, offset <= storage.length {
                    candidates.append(offset)
                }
            }
        }
        let insertion = view.characterIndexForInsertion(at: point)
        if insertion != NSNotFound, insertion >= 0, insertion <= storage.length, !candidates.contains(insertion) {
            candidates.append(insertion)
        }
        for position in candidates {
            guard let (line, lineRange, match) = item(in: view, at: position),
                  match.range(at: 4).location != NSNotFound else { continue }
            let marker = line.substring(with: match.range(at: 2))
            let isProjectedTask = view.shouldUseLivePreview(for: lineRange)
                && (marker == "-" || marker == "*" || marker == "+")
            let targetRange = isProjectedTask
                ? NSRange(location: lineRange.location + match.range(at: 2).location, length: 1)
                : NSRange(location: lineRange.location + match.range(at: 4).location, length: 3)
            let rect = view.firstRect(forCharacterRange: targetRange, actualRange: nil)
            let hitByScreen = !rect.isEmpty && rect.insetBy(dx: -3, dy: -2).contains(screenPoint)
            let hitByLayout: Bool
            if hitByScreen {
                hitByLayout = true
            } else if let layoutRect = taskGlyphViewRect(in: view, lineRange: lineRange, targetRange: targetRange) {
                hitByLayout = layoutRect.insetBy(dx: -3, dy: -2).contains(point)
            } else {
                hitByLayout = false
            }
            guard hitByLayout else { continue }
            window.makeFirstResponder(view)
            return toggleTask(in: view, at: lineRange.location)
        }
        return false
    }

    private func taskGlyphViewRect(in view: DiagramTextView, lineRange: NSRange, targetRange: NSRange) -> CGRect? {
        guard let manager = view.textLayoutManager,
              let content = manager.textContentManager,
              let startLoc = content.location(content.documentRange.location, offsetBy: lineRange.location) else {
            return nil
        }
        manager.ensureLayout(for: NSTextRange(location: startLoc))
        guard let fragment = manager.textLayoutFragment(for: startLoc) else { return nil }
        let localStartInPara = targetRange.location - lineRange.location
        let localEndInPara = NSMaxRange(targetRange) - lineRange.location
        for lineFragment in fragment.textLineFragments {
            let lineCharRange = lineFragment.characterRange
            guard localStartInPara >= lineCharRange.location,
                  localStartInPara < NSMaxRange(lineCharRange) else { continue }
            let startInLine = localStartInPara - lineCharRange.location
            let endInLine = min(localEndInPara - lineCharRange.location, lineFragment.attributedString.length)
            guard startInLine >= 0, endInLine >= startInLine,
                  endInLine <= lineFragment.attributedString.length else { continue }
            let startX = lineFragment.locationForCharacter(at: startInLine).x
            let endX = lineFragment.locationForCharacter(at: endInLine).x
            let width = max(endX - startX, CGFloat(view.bodyFontSize) * 0.85)
            let originX = view.textContainerInset.width
                + fragment.layoutFragmentFrame.minX
                + lineFragment.typographicBounds.minX
                + startX
            let originY = view.textContainerInset.height
                + fragment.layoutFragmentFrame.minY
                + lineFragment.typographicBounds.minY
            return CGRect(x: originX, y: originY, width: width, height: lineFragment.typographicBounds.height)
        }
        return nil
    }
    private func replace(_ view: DiagramTextView, range: NSRange, text: String) {
        guard view.isEditable else { return }
        view.breakUndoCoalescing()
        view.insertText(text, replacementRange: range)
        view.breakUndoCoalescing()
    }
}

/// 查找栏监视只等待真实显隐事件：没有轮询，任务也不强引用正文。
#if DEBUG
/// 记录只服务于显式检查观测，不参与焦点或查找决策。
@MainActor
final class FindBarMonitor {
    let serial: Int
    let startedAt = ProcessInfo.processInfo.systemUptime
    var cancelledAt: Double?
    var exitedAt: Double?
    var iterations = 0
    var task: Task<Void, Never>?
    var continuation: AsyncStream<Void>.Continuation?
    init(serial: Int) { self.serial = serial }
    func cancel() {
        guard exitedAt == nil else { return }
        if cancelledAt == nil { cancelledAt = ProcessInfo.processInfo.systemUptime }
        continuation?.finish()
        task?.cancel()
    }
    func finish() {
        continuation?.yield()
        continuation?.finish()
    }
    var inspection: [String: Any] {
        var row: [String: Any] = ["serial": serial, "started_ms": startedAt * 1000,
                                  "iterations": iterations, "active": exitedAt == nil]
        if let cancelledAt { row["cancelled_ms"] = cancelledAt * 1000 }
        if let exitedAt { row["exited_ms"] = exitedAt * 1000 }
        if let cancelledAt, let exitedAt { row["cancel_to_exit_ms"] = (exitedAt - cancelledAt) * 1000 }
        return row
    }
}
#endif

extension DiagramTextView {
    @objc func alignTableSource(_ sender: Any?) { editingCoordinator?.alignTable() }
    override func insertNewline(_ sender: Any?) {
        if !editorActions.newline(in: self) { super.insertNewline(sender) }
    }
    override func insertTab(_ sender: Any?) {
        if !editorActions.indent(in: self, backwards: false) { super.insertTab(sender) }
    }
    override func insertBacktab(_ sender: Any?) {
        if !editorActions.indent(in: self, backwards: true) { super.insertBacktab(sender) }
    }
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if mods == [.shift, .option, .command],
           event.charactersIgnoringModifiers?.lowercased() == "t", isEditable,
           !isPlainTextDocument {
            alignTableSource(nil); return true
        }
        if mods == .command,
           event.charactersIgnoringModifiers == "\r", editorActions.toggleTask(in: self) { return true }
        if mods == .command,
           window?.firstResponder === self,
           isEditable, !isReading, isMarkdownDocument, !compositionActive, !hasMarkedText(),
           let key = event.charactersIgnoringModifiers?.lowercased() {
            if key == "b" {
                _ = applyFormatAction(.bold)
                return true
            }
            if key == "i" {
                _ = applyFormatAction(.italic)
                return true
            }
        }
        return super.performKeyEquivalent(with: event)
    }
    /// 每次查找命令都重启监视：旧任务必须立刻退出，不能残留轮询或强引用正文。
    override func performFindPanelAction(_ sender: Any?) {
        #if DEBUG
        findPanelActionCount += 1
        #endif
        let wasVisible = enclosingScrollView?.isFindBarVisible ?? false
        if isReading {
            ensureReadingFinder().performAction(sender)
        } else {
            super.performFindPanelAction(sender)
        }
        #if DEBUG
        let isVisible = enclosingScrollView?.isFindBarVisible ?? false
        if isVisible {
            // 显隐刚变化时容器回调已经建立监视；⌘G 这类原栏内命令才需要替换旧任务。
            if wasVisible == isVisible { startFindBarMonitor() }
        } else {
            cancelFindBarMonitor()
        }
        #else
        _ = wasVisible
        #endif
    }

    /// 滚动容器报告真实显隐变化；系统隐藏查找栏时可能先把焦点交给终端，
    /// 因此隐藏事件里同步归还焦点，再结束事件监视。
    func findBarVisibilityChanged(_ visible: Bool) {
        if visible {
            #if DEBUG
            if findBarMonitor == nil { startFindBarMonitor() }
            #endif
        } else {
            restoreFindBarFocus()
            #if DEBUG
            finishFindBarMonitor()
            #endif
        }
    }

    func restoreFindBarFocus() {
        guard !compositionActive, let window, window.isKeyWindow, window.firstResponder !== self else { return }
        window.makeFirstResponder(self)
    }

    #if DEBUG
    private func startFindBarMonitor() {
        guard let scroll = enclosingScrollView, scroll.isFindBarVisible else { return }
        if let previous = findBarMonitor {
            lastCancelledFindBarMonitor = previous
            previous.cancel()
        }
        findBarMonitorSerial += 1
        let monitor = FindBarMonitor(serial: findBarMonitorSerial)
        let (stream, continuation) = AsyncStream<Void>.makeStream()
        monitor.continuation = continuation
        monitor.task = Task { @MainActor [weak self] in
            defer { monitor.exitedAt = ProcessInfo.processInfo.systemUptime }
            for await _ in stream {
                monitor.iterations += 1
                guard !Task.isCancelled, let self else { break }
                // 同步路径已归还焦点；若宿主随后又移动 responder，这里兜底一次。
                self.restoreFindBarFocus()
                break
            }
        }
        findBarMonitor = monitor
    }

    private func finishFindBarMonitor() {
        guard let monitor = findBarMonitor else { return }
        monitor.finish()
        lastFinishedFindBarMonitor = monitor
        findBarMonitor = nil
    }

    func cancelFindBarMonitor() {
        guard let monitor = findBarMonitor else { return }
        lastCancelledFindBarMonitor = monitor
        monitor.cancel()
        findBarMonitor = nil
    }
    #endif
    private func forwardSuperMouseDown(_ event: NSEvent) {
        #if DEBUG
        if suppressSuperMouseDownForTesting {
            suppressedSuperMouseDownCountForTesting += 1
            return
        }
        #endif
        super.mouseDown(with: event)
    }
    override func mouseDown(with event: NSEvent) {
        onPaneActivate?()
        if !isReading {
            editingCoordinator?.userDidInteract()
            if tableEditor.isActive {
                tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
            }
        }
        if isReading {
            if isEmbedded {
                if Self.isUnmodifiedDoubleClick(event) {
                    if embeddedHitsInteractiveElement?(event) != true {
                        onEmbeddedDoubleClick?()
                    }
                    return
                }
                forwardSuperMouseDown(event)
                return
            }
            if !isPlainTextDocument,
               (readingCoordinator?.clickKnowledge(event) == true || readingCoordinator?.clickTask(event) == true) { return }
            if Self.isUnmodifiedDoubleClick(event),
               readingCoordinator?.handleDoubleClick(event) == true { return }
            forwardSuperMouseDown(event)
            return
        }
        if !isReading,
           editingCoordinator?.isReadOnlySource == true,
           !isEmbedded,
           !compositionActive,
           Self.isUnmodifiedDoubleClick(event),
           editingCoordinator?.handleReadOnlySourceDoubleClick(event) == true {
            return
        }
        if !isReading, openCollapsedTypography(at: event) { return }
        if !isReading, !isPlainTextDocument, !compositionActive, event.modifierFlags.contains(.command),
           let position = knowledgeCharacter(at: event), let onCommandLink,
           SourceStyleMask(rawValue: sourceStyling?.mask(at: position) ?? 0).containsAny([.wiki, .link]) {
            onCommandLink(position)
            return
        }
        if !editorActions.clickTask(in: self, event: event) { forwardSuperMouseDown(event) }
    }
    override func menu(for event: NSEvent) -> NSMenu? {
        let menu = super.menu(for: event)
        if isReading, !isPlainTextDocument {
            let item = NSMenuItem(title: L10n.string("Copy Markdown Source"), action: #selector(copyMarkdown(_:)), keyEquivalent: "")
            item.target = self; menu?.addItem(item)
        }
        return menu
    }
    @objc func copyMarkdown(_ sender: Any?) { readingCoordinator?.copyMarkdown() }
    override func paste(_ sender: Any?) { _ = readSelection(from: .general, type: .string) }
    override func pasteAsPlainText(_ sender: Any?) { paste(sender) }
    override func pasteAsRichText(_ sender: Any?) { paste(sender) }
    override func readSelection(from pboard: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        let plain = pboard.string(forType: .string) ?? pboard.data(forType: .rtf).flatMap {
            try? NSAttributedString(data: $0, options: [.documentType: NSAttributedString.DocumentType.rtf], documentAttributes: nil).string
        }
        guard isEditable, let text = plain else { return false }
        breakUndoCoalescing(); insertText(text, replacementRange: selectedRange()); breakUndoCoalescing()
        return true
    }
}
