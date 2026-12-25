import AppKit
import Foundation
import HortusApple
import HortusCore
import SwiftUI
import Synchronization

/// 单文件非递归监听订阅：独立阻塞线程等待 `StandaloneFileWatchHandle`，关闭时立即唤醒并 join 线程，确保零泄漏。
final class StandaloneFileWatchSubscription: Sendable {
    private final class Closing: @unchecked Sendable {
        private let lock = NSLock()
        private var value = false
        @discardableResult
        func set() -> Bool {
            lock.lock()
            defer { lock.unlock() }
            let first = !value
            value = true
            return first
        }
        var isSet: Bool {
            lock.lock()
            defer { lock.unlock() }
            return value
        }
    }

    let handle: StandaloneFileWatchHandle
    private let finished = DispatchGroup()
    private let closing = Closing()

    init(handle: StandaloneFileWatchHandle, onChange: @escaping @Sendable (String) -> Void) {
        self.handle = handle
        let finished = finished
        let closing = closing
        finished.enter()
        let thread = Thread {
            defer { finished.leave() }
            while true {
                let changed = handle.waitForChange()
                if closing.isSet || !changed { return }
                onChange(handle.canonicalPath())
            }
        }
        thread.name = "hortus-standalone-watch"
        thread.qualityOfService = .userInitiated
        thread.start()
    }

    deinit {
        close()
    }

    var isFinished: Bool {
        finished.wait(timeout: .now()) == .success
    }

    func close() {
        if closing.set() {
            handle.close()
        }
        finished.wait()
    }
}

/// 在同一串行队列上创建和关闭监听。即使主线程正在等待退出，也能收回刚返回的句柄。
final class StandaloneWatch: Sendable {
    private let queue = DispatchQueue(label: "app.hortus.standalone.watch", qos: .userInitiated)
    private let subscription = Mutex<StandaloneFileWatchSubscription?>(nil)

    init(open: @escaping @Sendable () throws -> StandaloneFileWatchHandle,
         onChange: @escaping @Sendable (String) -> Void) {
        queue.async { [self] in
            guard let handle = try? open() else { return }
            let watcher = StandaloneFileWatchSubscription(handle: handle, onChange: onChange)
            subscription.withLock { $0 = watcher }
        }
    }

    var isActive: Bool {
        subscription.withLock { $0.map { !$0.isFinished } ?? false }
    }

    deinit {
        let watcher = subscription.withLock { value in
            defer { value = nil }
            return value
        }
        if let watcher {
            queue.async { watcher.close() }
        }
    }

    func close(completion: @escaping @Sendable () -> Void) {
        queue.async { [self] in
            let watcher = subscription.withLock { value in
                defer { value = nil }
                return value
            }
            watcher?.close()
            completion()
        }
    }
}

/// 独立轻量单文件窗口控制器：持有单文件会话、非递归外改监听、纯内存专注模式、可选大纲与升格流程。
/// 全程不依赖文件夹 `root`，也不读写 `session.json` / `layout.toml`。
@Observable @MainActor
final class StandaloneDocumentController: Identifiable {
    let id: String
    weak var application: ApplicationWorkspace?
    @ObservationIgnored let core: WorkspaceCore
    @ObservationIgnored let diagrams = DiagramService()
    /// 原始传入路径（保留符号链接文件名与后缀语义）。
    let displayPath: String
    /// 当前规范磁盘路径（符号链接换靶刷新后实时同步）。
    private(set) var canonicalPath: String
    /// 当前规范父目录（供本地相对图片直解校验，不触发目录扫描）。
    private(set) var parentDir: String
    let document: NoteDocument
    var fontSize: Double
    var bodyFont: String?
    var codeFont: String?
    /// 可选单文大纲抽屉（默认收起，仅 Markdown 可展开，纯内存态不落盘）。
    var outlineVisible = false
    var outlineWidth: CGFloat = 240
    /// 轻量窗内纯内存 Mermaid 专注会话（不依赖 `root`，不读写库缓存）。
    var focusSession: DiagramFocusSession?
    var diagramRefreshToken = 0
    /// 克制的窗口底部轻量提示（如隐藏文件升格后保留原窗提示）。
    var noticeMessage: String?
    var closing = false
    var preparingClose = false
    /// 测试与自检观测：外部监听触发计数。
    private(set) var externalChangeCount = 0

    weak var window: NSWindow?
    @ObservationIgnored var focusGuard: ToolbarFocusGuard?

    func bindWindow(_ window: NSWindow) {
        guard self.window !== window || focusGuard == nil else { return }
        InspectionWindowPolicy.prepareWindow(window)
        self.window = window
        focusGuard = ToolbarFocusGuard(window: window, mode: .mainWindow)
    }
    /// 测试注入未保存关闭确认决策；生产环境使用原生 `NSAlert`。
    @ObservationIgnored var promptUnsaved: (([String], Bool) -> UnsavedDecision)?

    @ObservationIgnored private var watch: StandaloneWatch?
    @ObservationIgnored private var toggleTask: Task<Void, Never>?
    @ObservationIgnored private var focusEditorTask: Task<Void, Never>?
    @ObservationIgnored private var noticeTask: Task<Void, Never>?
    @ObservationIgnored private var stopped = false

    init(
        id: String = UUID().uuidString,
        application: ApplicationWorkspace? = nil,
        core: WorkspaceCore,
        displayPath: String,
        canonicalPath: String,
        parentDir: String,
        document: NoteDocument,
        fontSize: Double = 15.0,
        bodyFont: String? = nil,
        codeFont: String? = nil,
        openWatcher: (@Sendable () throws -> StandaloneFileWatchHandle)? = nil
    ) {
        self.id = id
        self.application = application
        self.core = core
        self.displayPath = displayPath
        self.canonicalPath = canonicalPath
        self.parentDir = parentDir
        self.document = document
        self.fontSize = fontSize
        self.bodyFont = bodyFont
        self.codeFont = codeFont
        bindDocument()
        watch = StandaloneWatch(open: openWatcher ?? { try core.watchStandaloneFile(path: displayPath) }) {
            [weak self] nextCanonical in
            Task { @MainActor [weak self] in
                self?.handleExternalChange(canonicalPath: nextCanonical)
            }
        }
    }

    /// 设置热生效：同步字号、正文字体与代码字体至单文件轻量窗。
    func applySettings(fontSize: Double, bodyFont: String?, codeFont: String?) {
        self.fontSize = fontSize
        self.bodyFont = bodyFont
        self.codeFont = codeFont
    }

    var displayFileName: String {
        StandalonePathFormatting.displayFileName(for: displayPath)
    }

    var shortenedParentDirectory: String {
        StandalonePathFormatting.shortenedParentDirectory(for: displayPath)
    }

    var textView: DiagramTextView? { document.mountedTextView }

    var canOpenContainingFolder: Bool { !closing && !preparingClose && application != nil }

    var canToggleOutline: Bool { document.isMarkdown }

    var canAlignTableSource: Bool { !document.reading && document.isMarkdown }

    var canToggleSourceMode: Bool { document.isMarkdown }

    var isCurrentSourceMode: Bool { document.isMarkdown && document.sourceMode }

    var canFocusDiagram: Bool { focusSession != nil || document.hasPreparedDiagrams }

    var hasActiveWatcher: Bool {
        watch?.isActive == true
    }

    // MARK: - 文档绑定与原生窗口属性同步

    private func bindDocument() {
        document.onMetadataChange = { [weak self] in
            guard let self else { return }
            self.syncMetadataFromDocument()
            self.syncWindowProperties()
            if !self.document.isMarkdown && self.outlineVisible {
                self.outlineVisible = false
            }
        }
        document.onCopy = { [weak self] copyPath in
            guard let self else { return }
            Task { @MainActor [weak self] in
                await self?.application?.openExternalPath(copyPath)
            }
        }
        document.onDiagramAvailabilityChange = { [weak self] in
            self?.syncFocusDiagramMenu()
        }
    }

    private func syncMetadataFromDocument() {
        if canonicalPath != document.canonicalPath {
            canonicalPath = document.canonicalPath
        }
        if parentDir != document.parentDir {
            parentDir = document.parentDir
        }
    }

    func syncWindowProperties() {
        guard let window else { return }
        if window.title != displayFileName {
            window.title = displayFileName
        }
        let subtitle = shortenedParentDirectory
        if window.subtitle != subtitle {
            window.subtitle = subtitle
        }
        let targetURL = URL(fileURLWithPath: canonicalPath)
        if window.representedURL != targetURL {
            window.representedURL = targetURL
        }
        if window.isDocumentEdited != document.dirty {
            window.isDocumentEdited = document.dirty
        }
    }

    func syncFocusDiagramMenu() {
        guard let application, application.activeStandalone === self else { return }
        FocusMenuState.setEnabled(canFocusDiagram)
    }

    // MARK: - 非递归外部文件监听

    private func handleExternalChange(canonicalPath nextCanonical: String) {
        guard !stopped else { return }
        externalChangeCount += 1
        if !nextCanonical.isEmpty && canonicalPath != nextCanonical {
            canonicalPath = nextCanonical
            parentDir = URL(fileURLWithPath: nextCanonical).deletingLastPathComponent().path
            syncWindowProperties()
        }
        document.refresh()
        if document.mountedTextView?.mediaViews.contains(where: { $0.hasMissingImageMedia }) == true {
            Task { @MainActor [weak self] in
                await LocalImageCache.shared.invalidateFailed()
                guard let self, !self.stopped, let view = self.document.mountedTextView,
                      view.mediaViews.contains(where: { $0.hasMissingImageMedia }) else { return }
                if view.isReading { view.readingCoordinator?.refresh(force: true) }
                else { view.editingCoordinator?.schedule(force: true) }
            }
        }
    }

    func stopWatchingAndWait() async {
        await withCheckedContinuation { continuation in
            stopWatchingOnBackground { continuation.resume() }
        }
    }

    func stopWatchingOnBackground(completion: @escaping @Sendable () -> Void) {
        stopped = true
        guard let watch else { completion(); return }
        watch.close(completion: completion)
    }

    // MARK: - 视图切换、源码模式、大纲与保存

    func toggleOutline() {
        guard canToggleOutline else { return }
        outlineVisible.toggle()
    }

    func revealHeading(_ heading: DocumentHeading) {
        guard document.outlineRevision == document.revision else { return }
        if focusSession != nil { exitFocus(restore: false) }
        let start = Int(heading.start)
        document.activeHeadingStart = start
        document.sourceAnchor = start
        document.sourceSelectionLength = 0
        document.sourceAnchorViewportOffset = nil
        guard let view = document.mountedTextView else { return }
        if let coordinator = view.readingCoordinator {
            coordinator.reveal(source: start, length: 0)
        } else {
            let location = max(0, min(start, view.sourceUTF16Length))
            view.revealCharacter(at: location)
            view.setSelectedRange(NSRange(location: location, length: 0))
            if view.isEditable {
                view.window?.makeFirstResponder(view)
            }
        }
    }

    func revealHeadingTitle(_ title: String) {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if let heading = document.headings.first(where: {
            $0.title.trimmingCharacters(in: .whitespacesAndNewlines).caseInsensitiveCompare(trimmed) == .orderedSame
        }) {
            revealHeading(heading)
        } else {
            showNotice(L10n.string("No heading found for “%@”", trimmed))
        }
    }

    func revealLineRange(_ reveal: SourceLineReveal) {
        if focusSession != nil { exitFocus(restore: false) }
        let computed = SourceLineUtilities.utf16Range(for: reveal, in: document.text)
        #if DEBUG
        document.lastRevealedLineRange = computed.clampedStartLine...computed.clampedEndLine
        #endif
        document.sourceAnchor = computed.range.location
        document.sourceSelectionLength = 0
        document.sourceAnchorViewportOffset = nil
        document.pendingLineReveal = reveal
        guard let view = document.mountedTextView else { return }
        if let coordinator = view.readingCoordinator {
            coordinator.revealLineRange(reveal)
        } else if let coordinator = view.editingCoordinator {
            coordinator.revealLineRange(reveal)
        }
    }

    func openSourceLink(_ rawLink: String) {
        guard let application else { return }
        Task { @MainActor [weak self] in
            guard let self else { return }
            _ = await SourceNavigator.openSourceLink(
                rawLink: rawLink,
                sourceFilePath: self.displayPath,
                standaloneController: self,
                application: application
            )
        }
    }

    func openWikiLink(target: String, heading: String?) {
        guard let application else { return }
        Task { @MainActor [weak self] in
            guard let self else { return }
            _ = await SourceNavigator.openWikiLink(
                sourcePath: self.displayPath,
                target: target,
                heading: heading,
                standaloneController: self,
                application: application
            )
        }
    }

    func toggleView() {
        if focusSession != nil { exitFocus(restore: false) }
        enqueueViewSwitch { [weak self] in await self?.toggleCurrentView() }
    }

    func toggleSourceMode() {
        guard canToggleSourceMode else { return }
        if focusSession != nil { exitFocus(restore: false) }
        enqueueViewSwitch { [weak self] in await self?.toggleCurrentSourceMode() }
    }

    private func captureReadingAnchor(from view: DiagramTextView) {
        let preservedOffset = document.sourceAnchorViewportOffset
        guard let coordinator = view.readingCoordinator else { return }
        if coordinator.revealPending {
            if let pendingLocation = coordinator.pendingRevealLocation {
                document.sourceAnchor = pendingLocation
            }
            document.sourceAnchorViewportOffset = coordinator.pendingRevealOffset ?? preservedOffset
            return
        }
        let selected = view.selectedRange()
        let position = selected.length > 0 ? selected.location : coordinator.visibleInsertionPosition()
        var mapped: Int?
        var anchorDisplayPosition: Int?
        if selected.length == 0, coordinator.atDocumentBottom() {
            mapped = coordinator.sourceLength
        } else if let position, let source = coordinator.sourcePosition(at: position) {
            mapped = source
            anchorDisplayPosition = position
        } else if let fallback = coordinator.visibleInsertionPosition() {
            mapped = coordinator.sourcePosition(at: fallback)
            anchorDisplayPosition = fallback
        }
        if let mapped {
            document.sourceAnchor = mapped
            if selected.length == 0 { document.sourceSelectionLength = 0 }
            document.sourceAnchorViewportOffset = anchorDisplayPosition.flatMap {
                view.viewportOffsetForCharacter(at: $0)
            }
        } else {
            document.sourceAnchorViewportOffset = preservedOffset
        }
    }

    private func captureSourceSurfaceAnchor(from view: DiagramTextView) {
        let preservedOffset = document.sourceAnchorViewportOffset
        if let coordinator = view.editingCoordinator, coordinator.hasPendingInitialAnchor {
            if let pendingLocation = coordinator.pendingInitialAnchorLocation {
                document.sourceAnchor = pendingLocation
            }
            document.sourceAnchorViewportOffset = coordinator.pendingInitialAnchorOffset ?? preservedOffset
            return
        }
        let selected = view.selectedRange()
        if selected.location != NSNotFound, selected.location >= 0,
           selected.location <= view.sourceUTF16Length,
           view.sourceUTF16Length > 0 || document.text.isEmpty {
            if let offset = view.viewportOffsetForCharacter(at: selected.location) {
                document.sourceAnchor = selected.location
                document.sourceSelectionLength = 0
                document.sourceAnchorViewportOffset = offset
            } else if let visible = view.visibleViewportAnchor() {
                document.sourceAnchor = visible.location
                document.sourceSelectionLength = 0
                document.sourceAnchorViewportOffset = visible.offset
            } else {
                document.sourceAnchor = selected.location
                document.sourceSelectionLength = 0
                document.sourceAnchorViewportOffset = preservedOffset
            }
        }
    }

    func toggleCurrentSourceMode() async {
        guard document.isMarkdown, !document.marked else { return }
        let next = !document.sourceMode
        if document.reading {
            if next {
                if let view = textView, view.readingCoordinator != nil {
                    captureReadingAnchor(from: view)
                }
                if document.initialSourceStyles == nil {
                    document.initialSourceStyles = SourceStyling.request(document.io, since: .max, force: true)
                }
            } else if let view = textView, !view.isReading {
                guard !view.compositionActive, !view.hasMarkedText() else { return }
                captureSourceSurfaceAnchor(from: view)
            }
            document.sourceMode = next
            return
        }
        if let view = document.mountedTextView, !view.isReading {
            guard !view.compositionActive, !view.hasMarkedText(),
                  !(view.tableEditor.isActive && view.tableEditor.isComposing) else { return }
            view.setSourceMode(next)
            if view.sourceMode == next {
                document.sourceMode = next
            }
            return
        }
        document.sourceMode = next
    }

    func switchToEditing(
        anchor: Int,
        selectionLength: Int,
        viewportOffset: CGFloat? = nil,
        entryTarget: EditingEntryTarget = .prose
    ) {
        enqueueViewSwitch { [weak self] in
            await self?.enterEditing(
                anchor: anchor,
                selectionLength: selectionLength,
                viewportOffset: viewportOffset,
                entryTarget: entryTarget
            )
        }
    }

    private func enqueueViewSwitch(_ operation: @escaping @MainActor () async -> Void) {
        let previous = toggleTask
        toggleTask = Task {
            _ = await previous?.value
            await operation()
        }
    }

    private func enterEditing(
        anchor: Int,
        selectionLength: Int,
        viewportOffset: CGFloat?,
        entryTarget: EditingEntryTarget
    ) async {
        guard !document.marked else { return }
        document.sourceAnchor = anchor
        document.sourceSelectionLength = selectionLength
        document.sourceAnchorViewportOffset = viewportOffset
        document.pendingEditingEntryTarget = entryTarget
        if document.reading {
            if document.initialSourceStyles == nil {
                document.initialSourceStyles = SourceStyling.request(document.io, since: .max, force: true)
            }
            document.reading = false
        }
        focusEditor()
    }

    func toggleCurrentView() async {
        document.pendingEditingEntryTarget = nil
        if !document.reading,
           let editing = textView.flatMap({ $0.isReading ? nil : $0 }),
           editing.tableEditor.isActive {
            _ = document.commitPendingTableDraft(finishComposition: true)
        }
        guard !document.marked else { return }
        if document.reading {
            let preservedOffset = document.sourceAnchorViewportOffset
            if let view = textView, let coordinator = view.readingCoordinator {
                if coordinator.revealPending {
                    if let pendingLocation = coordinator.pendingRevealLocation {
                        document.sourceAnchor = pendingLocation
                    }
                    document.sourceAnchorViewportOffset = coordinator.pendingRevealOffset ?? preservedOffset
                } else {
                    let selected = view.selectedRange()
                    let position = selected.length > 0 ? selected.location : coordinator.visibleInsertionPosition()
                    var mapped: Int?
                    var anchorDisplayPosition: Int?
                    if selected.length == 0, coordinator.atDocumentBottom() {
                        mapped = coordinator.sourceLength
                    } else if let position, let source = coordinator.sourcePosition(at: position) {
                        mapped = source
                        anchorDisplayPosition = position
                    } else if let fallback = coordinator.visibleInsertionPosition() {
                        mapped = coordinator.sourcePosition(at: fallback)
                        anchorDisplayPosition = fallback
                    }
                    if let mapped {
                        document.sourceAnchor = mapped
                        if selected.length == 0 { document.sourceSelectionLength = 0 }
                        document.sourceAnchorViewportOffset = anchorDisplayPosition.flatMap {
                            view.viewportOffsetForCharacter(at: $0)
                        }
                    } else {
                        document.sourceAnchorViewportOffset = preservedOffset
                    }
                }
            }
            if document.initialSourceStyles == nil {
                document.initialSourceStyles = SourceStyling.request(document.io, since: .max, force: true)
            }
        } else {
            let preservedOffset = document.sourceAnchorViewportOffset
            let editing = textView.flatMap { $0.isReading ? nil : $0 }
            if let editing {
                if editing.tableEditor.isActive {
                    _ = document.commitPendingTableDraft(finishComposition: true)
                    if let tableRange = editing.tableEditor.activeProjectedRange,
                       tableRange.location >= 0, tableRange.location <= editing.sourceUTF16Length {
                        document.sourceAnchor = tableRange.location
                        document.sourceSelectionLength = 0
                        document.sourceAnchorViewportOffset = editing.viewportOffsetForCharacter(at: tableRange.location)
                    }
                } else if let coordinator = editing.editingCoordinator, coordinator.hasPendingInitialAnchor {
                    if let pendingLocation = coordinator.pendingInitialAnchorLocation {
                        document.sourceAnchor = pendingLocation
                    }
                    document.sourceAnchorViewportOffset = coordinator.pendingInitialAnchorOffset ?? preservedOffset
                } else {
                    let selected = editing.selectedRange()
                    if selected.location != NSNotFound, selected.location >= 0,
                       selected.location <= editing.sourceUTF16Length,
                       editing.sourceUTF16Length > 0 || document.text.isEmpty {
                        document.sourceAnchor = selected.location
                        document.sourceSelectionLength = 0
                        document.sourceAnchorViewportOffset = editing.viewportOffsetForCharacter(at: selected.location)
                    }
                }
            }
            await document.saveNow()
            guard !document.dirty, document.issue != .saveFailed, document.issue != .conflict else { return }
        }
        document.reading.toggle()
        if !document.reading { focusEditor() }
    }

    func focusEditor() {
        focusEditorTask?.cancel()
        focusEditorTask = nil
        guard let window = self.window ?? NSApp?.keyWindow else { return }
        focusEditorTask = Task { @MainActor [weak self, weak window] in
            defer { self?.focusEditorTask = nil }
            for _ in 0..<80 {
                guard !Task.isCancelled, let self, let window else { return }
                guard !self.document.reading, !self.stopped, !self.closing else { return }
                if let view = self.document.mountedTextView, !view.isReading, view.window === window {
                    if view.tableEditor.isActive { return }
                    if view.isEditable, window.makeFirstResponder(view) { return }
                }
                do { try await Task.sleep(for: .milliseconds(10)) } catch { return }
            }
        }
    }

    func saveCurrent() {
        document.mountedTextView?.tableEditor.commitCurrentCellIfPossible()
        Task { await document.saveNow() }
    }

    func saveAllDocuments() async {
        document.mountedTextView?.tableEditor.commitCurrentCellIfPossible()
        await document.saveNow()
    }

    // MARK: - 纯内存 Mermaid 专注模式（无 root 依赖、不写库缓存）

    func focusTarget() -> NoteDiagram? {
        guard let view = document.mountedTextView else { return nil }
        let prepared = view.blocks.filter { $0.prepared != nil }
        guard !prepared.isEmpty else { return nil }
        if !document.reading, let caret = view.selectedRanges.first?.rangeValue.location,
           let block = prepared.first(where: { NSLocationInRange(caret, $0.range) }) {
            return block
        }
        if let visible = prepared.first(where: { block in
            view.diagramViews[block.ordinal].map { !$0.isHidden && $0.frame.intersects(view.visibleRect) } ?? false
        }) { return visible }
        return prepared.first
    }

    func enterFocus(block ordinal: UInt32) {
        guard focusSession == nil, let view = document.mountedTextView else { return }
        focusSession = DiagramFocusSession(
            note: displayFileName,
            vault: "",
            ordinal: ordinal,
            document: document,
            reading: document.reading,
            selection: view.selectedRanges.first?.rangeValue ?? NSRange(location: 0, length: 0),
            scroll: view.enclosingScrollView?.contentView.bounds.origin ?? .zero,
            initial: nil
        )
        syncFocusDiagramMenu()
    }

    func toggleFocusMode() {
        if focusSession != nil { exitFocus() }
        else if let target = focusTarget() { enterFocus(block: target.ordinal) }
    }

    func exitFocus(restore: Bool = true) {
        guard let session = focusSession else { return }
        focusSession = nil
        syncFocusDiagramMenu()
        guard restore else { return }
        Task { @MainActor [weak self] in
            await Task.yield()
            guard let self, !self.stopped, self.focusSession == nil,
                  let view = self.document.mountedTextView else { return }
            if let scroll = view.enclosingScrollView {
                scroll.contentView.scroll(to: session.scroll)
                scroll.reflectScrolledClipView(scroll.contentView)
            }
            if !self.document.reading {
                let limit = view.sourceUTF16Length
                let loc = min(max(0, session.selection.location), limit)
                let len = min(max(0, session.selection.length), limit - loc)
                view.setSelectedRange(NSRange(location: loc, length: len))
            }
            view.window?.makeFirstResponder(view)
        }
    }

    func jumpFromFocus(range: NSRange) {
        guard focusSession != nil else { return }
        exitFocus(restore: false)
        if document.reading {
            switchToEditing(anchor: range.location, selectionLength: range.length)
        } else {
            Task { @MainActor [weak self] in
                for _ in 0..<80 {
                    guard let self, !self.stopped, !self.document.reading else { return }
                    if let view = self.document.mountedTextView, !view.isReading, view.window != nil {
                        let limit = view.sourceUTF16Length
                        let loc = min(max(0, range.location), limit)
                        let len = min(max(0, range.length), limit - loc)
                        let clamped = NSRange(location: loc, length: len)
                        view.window?.makeFirstResponder(view)
                        view.setSelectedRange(clamped)
                        view.scrollRangeToVisible(clamped)
                        return
                    }
                    try? await Task.sleep(for: .milliseconds(10))
                }
            }
        }
    }

    func refreshDiagramBodies() { diagramRefreshToken &+= 1 }

    // MARK: - 未保存关闭保护闸门与「打开所在文件夹」一键升格

    func prepareDocumentForClose(allowAbandonOnDiscard: Bool = true) async -> Workspace.DocumentsCloseResult {
        guard !preparingClose else { return .cancelled }
        preparingClose = true
        defer { preparingClose = false }
        while true {
            _ = document.commitPendingTableDraft(finishComposition: true)
            let persistence = await document.prepareToClose()
            if persistence != .unsaved { return .ready }
            switch decideUnsaved([displayPath], quitting: false) {
            case .retry:
                continue
            case .discard:
                if allowAbandonOnDiscard {
                    document.abandon()
                }
                return .ready
            case .cancel:
                return .cancelled
            }
        }
    }

    func decideUnsaved(_ notes: [String], quitting: Bool) -> UnsavedDecision {
        if let promptUnsaved { return promptUnsaved(notes, quitting) }
        if let host = application?.terminationHost {
            return host.decideUnsaved(notes, quitting: quitting)
        }
        return Workspace.decideUnsavedAlert(notes, quitting: quitting)
    }

    /// 优先显示路径父目录，不可用时回退规范父目录。
    func preferredContainingFolder() -> String {
        let displayParent = URL(fileURLWithPath: displayPath).deletingLastPathComponent().path
        var isDirectory: ObjCBool = false
        if !displayParent.isEmpty,
           FileManager.default.fileExists(atPath: displayParent, isDirectory: &isDirectory),
           isDirectory.boolValue {
            return displayParent
        }
        return parentDir
    }

    /// 点击「打开所在文件夹」一键升格：
    /// 1. 先走统一未保存保存/确认闸门（用户取消则中止且解锁编辑器）；
    /// 2. 打开/激活所在文件夹窗口；
    /// 3. 属于可见树则转标签并安全关轻量窗；否则保留原轻量窗、提示用户并保证编辑/自动保存持续可用。
    @discardableResult
    func openContainingFolder() async -> Bool {
        guard canOpenContainingFolder, let application else { return false }
        let targetDir = preferredContainingFolder()
        let relativePath = resolveVaultRelativePath(vault: targetDir, filePath: displayPath)
        guard await prepareDocumentForClose(allowAbandonOnDiscard: relativePath != nil) == .ready else {
            return false
        }
        guard let folderRecord = await application.openFolderReturningRecord(targetDir) else {
            return false
        }
        if let relativePath {
            let target = application.owner(of: relativePath, from: folderRecord.workspace) ?? folderRecord
            target.workspace.openNote(relativePath)
            application.activate(target)
            await application.closeStandaloneAfterPromotion(self)
        } else {
            // 隐藏文件 / 超限 / 符号链接不在文件夹可见树内：保留轻量窗，确保关闭闸门完全解除不锁死编辑。
            closing = false
            preparingClose = false
            showNotice(L10n.string("Opened containing folder; this file remains open in this window"))
        }
        return true
    }

    func showNotice(_ message: String) {
        noticeTask?.cancel()
        noticeMessage = message
        noticeTask = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(5)) } catch { return }
            self?.noticeMessage = nil
        }
    }

    func requestClose() {
        application?.requestCloseStandalone(self)
    }

    // MARK: - 退出协同

    var detaching = false

    func prepareShutdown(
        exemptedRevisions: [ObjectIdentifier: UInt64] = [:],
        completion: @escaping @Sendable ([String]) -> Void
    ) {
        if exemptedRevisions[ObjectIdentifier(document)] == document.revision {
            completion([])
            return
        }
        _ = document.commitPendingTableDraft(finishComposition: true)
        let io = document.io
        let path = displayPath
        let noteWrite = !document.marked
        io.queue.async {
            let unsaved = io.prepareForCloseOnQueue(noteWrite: noteWrite).persistence == .unsaved
            let result = unsaved ? [path] : []
            RunLoop.main.perform(inModes: [.common]) {
                MainActor.assumeIsolated { completion(result) }
            }
        }
    }

    func beginShutdownCleanup(completion: @escaping @Sendable () -> Void) {
        noticeTask?.cancel()
        toggleTask?.cancel()
        focusSession = nil
        document.stopForShutdown()
        stopWatchingOnBackground(completion: completion)
    }

    func abandonForShutdown(completion: @escaping @MainActor @Sendable () -> Void) {
        document.stopForShutdown()
        let session = document.io.session
        let group = DispatchGroup()
        group.enter()
        document.io.queue.async {
            _ = try? session.recover(restore: false)
            group.leave()
        }
        group.enter()
        stopWatchingOnBackground { group.leave() }
        group.notify(queue: .main) {
            MainActor.assumeIsolated { completion() }
        }
    }
}
