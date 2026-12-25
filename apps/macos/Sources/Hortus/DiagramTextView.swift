import AppKit
import SwiftUI
import HortusCore

/// 阅读与编辑共享的舒适最大列宽计算：保持滚动容器铺满窗口，通过动态水平内边距居中正文。
enum ReadingColumnLayout {
    static let minimumInset: CGFloat = 30
    static let minimumTargetWidth: CGFloat = 760
    static let maximumTargetWidth: CGFloat = 960
    static let defaultTargetWidth: CGFloat = 840

    static func targetWidth(fontSize: Double) -> CGFloat {
        min(maximumTargetWidth, max(minimumTargetWidth, (defaultTargetWidth * CGFloat(fontSize) / 15.0).rounded()))
    }

    static func horizontalInset(availableWidth: CGFloat, fontSize: Double, isMmd: Bool, isEmbedded: Bool) -> CGFloat {
        guard !isEmbedded, !isMmd else { return minimumInset }
        let target = targetWidth(fontSize: fontSize)
        if availableWidth > target + minimumInset * 2 {
            return floor((availableWidth - target) / 2)
        }
        return minimumInset
    }
}

/// 阅读与编辑共享的滚动容器：legacy 滚动条始终预留同一宽度，文档宽度不随其显隐变化。
final class DiagramScrollView: NSScrollView {
    private var lastTopInset: CGFloat = 0

    /// NSTextFinder 通过容器属性显隐查找栏；把真实变化交给正文，替代轮询。
    override var isFindBarVisible: Bool {
        get { super.isFindBarVisible }
        set {
            let wasVisible = super.isFindBarVisible
            super.isFindBarVisible = newValue
            guard wasVisible != newValue else { return }
            (documentView as? DiagramTextView)?.findBarVisibilityChanged(newValue)
        }
    }
    var stableContentWidth: CGFloat {
        let reserved = scrollerStyle == .legacy && hasVerticalScroller
            ? NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) : 0
        return max(120, bounds.width - reserved)
    }
    /// 未排布时 bounds 为零；120 只是稳定下限，不能当作布局就绪信号。
    var hasSettledWidth: Bool { bounds.width > 0.5 }

    override func tile() {
        super.tile()
        synchronizeDocumentWidth()
        let currentTopInset = contentInsets.top
        if abs(currentTopInset - lastTopInset) > 0.25 {
            let wasAtTop = abs(contentView.bounds.origin.y + lastTopInset) <= 1.0
            lastTopInset = currentTopInset
            if wasAtTop {
                contentView.scroll(to: NSPoint(x: contentView.bounds.origin.x, y: -currentTopInset))
                reflectScrolledClipView(contentView)
            }
        }
    }

    override func layout() {
        super.layout()
        synchronizeDocumentWidth()
    }

    private func synchronizeDocumentWidth() {
        guard let documentView else { return }
        let width = stableContentWidth
        let visibleHeight = max(0, contentView.bounds.height - contentInsets.top - contentInsets.bottom)
        let height = max(documentView.frame.height, visibleHeight)
        if abs(documentView.frame.width - width) > 0.25 || abs(documentView.frame.height - height) > 0.25 {
            documentView.setFrameSize(NSSize(width: width, height: height))
        }
    }
}

struct NoteText: NSViewRepresentable {
    let text, path, vault: String
    let fontSize: Double
    let service: DiagramService
    let core: WorkspaceCore?
    var document: NoteDocument? = nil
    var sourceMode: Bool = false
    var readOnlySource: Bool = false
    let remember: (UInt32, [String]) -> Void
    var onFocus: ((UInt32) -> Void)? = nil
    var onActivate: (() -> Void)? = nil
    var refreshToken: Int = 0

    var knowledgeHandle: VaultHandle? = nil
    var knowledgeVersion = 0
    var knowledgeLocked = false
    var openLink: ((String, String?) -> Void)? = nil
    var openResolvedLink: ((String, String?) -> Void)? = nil
    var openSourceLink: ((String) -> Void)? = nil
    var openSourceEntry: ((Int, Int, CGFloat?, EditingEntryTarget) -> Void)? = nil
    var showTag: ((String) -> Void)? = nil
    var mathService: MathService = .shared
    var bodyFont: String? = nil
    var codeFont: String? = nil
    func makeCoordinator() -> Host { Host() }
    func makeNSView(context: Context) -> NSView {
        let container = NSView()
        context.coordinator.container = container
        context.coordinator.update(self)
        return container
    }
    func updateNSView(_ container: NSView, context: Context) { context.coordinator.update(self) }
    static func dismantleNSView(_ container: NSView, coordinator: Host) { coordinator.destroy() }

    /// SwiftUI 只持有容器；移动时实际 NSTextView、协调器和撤销管理器一起换容器。
    @MainActor final class Surface {
        let scroll: NSScrollView
        let editor: EditorCoordinator
        init(scroll: NSScrollView, editor: EditorCoordinator) { self.scroll = scroll; self.editor = editor }
        func dispose() { NoteText.destroy(self) }
    }
    @MainActor final class Host {
        weak var container: NSView?
        var surface: Surface?
        weak var transferred: NoteDocument?
        func update(_ input: NoteText) {
            if transferred != nil && transferred !== input.document {
                transferred = nil
            }
            guard transferred == nil || transferred !== input.document else { return }
            if let incoming = input.document?.transferredEditor {
                input.document?.transferredEditor = nil
                if let existing = surface {
                    NoteText.destroy(existing)
                }
                surface = incoming
                if let container {
                    incoming.editor.host = self
                    incoming.scroll.frame = container.bounds
                    incoming.scroll.autoresizingMask = [.width, .height]
                    container.addSubview(incoming.scroll)
                }
            } else if surface == nil {
                surface = NoteText.makeSurface()
                guard let surface, let container else { return }
                surface.editor.host = self
                surface.scroll.frame = container.bounds
                surface.scroll.autoresizingMask = [.width, .height]
                container.addSubview(surface.scroll)
            }
            surface?.editor.update(input)
        }
        func take() -> Surface? {
            let value = surface
            transferred = value?.editor.document
            value?.scroll.removeFromSuperview()
            value?.editor.host = nil
            surface = nil
            return value
        }
        func destroy() {
            if let surface { NoteText.destroy(surface) }
            surface = nil
        }
    }
    private static func makeSurface() -> Surface {
        let coordinator = EditorCoordinator()
        let scroll = DiagramScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.hasHorizontalScroller = false
        scroll.autohidesScrollers = true
        scroll.automaticallyAdjustsContentInsets = true
        scroll.contentView.postsBoundsChangedNotifications = true
        let view = DiagramTextView(diagramLayout: true)
        view.isSelectable = true
        view.isRichText = false
        view.usesFindBar = true
        view.allowsUndo = true
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticDashSubstitutionEnabled = false
        view.isAutomaticTextReplacementEnabled = false
        view.isAutomaticSpellingCorrectionEnabled = false
        view.drawsBackground = false
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.textContainerInset = NSSize(width: 30, height: 24)
        view.textContainer?.lineFragmentPadding = 0
        view.textContainer?.widthTracksTextView = true
        view.autoresizingMask = [.width]
        scroll.documentView = view
        coordinator.view = view
        view.editingCoordinator = coordinator
        return Surface(scroll: scroll, editor: coordinator)
    }
    private static func destroy(_ surface: Surface) {
        let scroll = surface.scroll, coordinator = surface.editor
        coordinator.detach()
        (scroll.documentView as? DiagramTextView)?.tearDownForRemoval()
        scroll.documentView = nil
        coordinator.view = nil
    }

    @MainActor
    final class EditorCoordinator: NSObject, @preconcurrency NSTextLayoutManagerDelegate,
                             @preconcurrency NSTextStorageDelegate, NSTextViewDelegate {
        weak var view: DiagramTextView?
        weak var host: Host?
        var task: Task<Void, Never>?
        let styling = SourceStyling()
        private var input: NoteText?
        var document: NoteDocument? { input?.document }
        var isReadOnlySource: Bool { input?.readOnlySource == true }
        var retainedBlockCount: Int { blocks.count }
        /// 图块排版结果只在原生视图里，菜单状态需要可观察的镜像。
        private func syncPreparedDiagrams() {
            document?.hasPreparedDiagrams = view?.blocks.contains { $0.prepared != nil } ?? false
        }
        private var blocks: [NoteDiagram] = []
        private var preparedMath: [PreparedMathBlock] = []
        private var generation = 0
        private var lastWidth = 0.0
        private var lastDark = false
        private var lastIncreasedContrast = false
        private var lastFontSize = 0.0
        private var lastBodyFont: String?
        private var lastCodeFont: String?
        private var lastScrollerStyle: NSScroller.Style?
        private var suppress = false
        private var loading = false
        private var suppressSelection = false
        private var changeScheduled = false
        private var pendingListRefreshRange: NSRange?
        private var scrollObserver: NSObjectProtocol?
        private var liveScrollObserver: NSObjectProtocol?
        private var endLiveScrollObserver: NSObjectProtocol?
        private var userLiveScrolling = false
        private var interactionGeneration: UInt64 = 0
        private var pendingEditMayTouchRichSyntax = false
        private var outlineScrollTask: Task<Void, Never>?
        private var formatContextTask: Task<Void, Never>?
        private var formatContextGeneration = 0
        #if DEBUG
        private(set) var formatContextQueryCount = 0
        private(set) var lastFormatContextWindowUTF16Length = 0
        func setDocumentForFormatContextTesting(_ document: NoteDocument) {
            self.input = NoteText(
                text: "",
                path: view?.representedPath ?? "",
                vault: "",
                fontSize: 15,
                service: DiagramService(),
                core: nil,
                document: document,
                remember: { _, _ in }
            )
            self.loading = false
        }
        #endif
        private struct PendingInitialAnchor {
            let location: Int
            let length: Int
            let viewportOffset: CGFloat?
            let entryTarget: EditingEntryTarget
            let restoreSelection: Bool

            init(
                location: Int,
                length: Int,
                viewportOffset: CGFloat?,
                entryTarget: EditingEntryTarget,
                restoreSelection: Bool = true
            ) {
                self.location = location
                self.length = length
                self.viewportOffset = viewportOffset
                self.entryTarget = entryTarget
                self.restoreSelection = restoreSelection
            }
        }

        /// 只读切入编辑等初始定位的首屏保锚状态；首轮样式与媒体落稳或用户主动交互后立即释放。
        private var pendingInitialAnchor: PendingInitialAnchor?
        private var awaitingInitialStyles = false
        private var awaitingInitialMedia = false
        private var appliedInitialAnchorOnce = false
        private var applyingInitialAnchor = false
        private var layoutSuppressionDepth = 0
        private var lastAnchorScrollY: CGFloat?
        private var initialAnchorToken = 0
        var hasPendingInitialAnchor: Bool { pendingInitialAnchor != nil }
        var pendingInitialAnchorLocation: Int? { pendingInitialAnchor?.location }
        var pendingInitialAnchorOffset: CGFloat? { pendingInitialAnchor?.viewportOffset }
        /// 等待首轮媒体落稳以激活表格原位编辑时，保持目标表格折叠不退回管道符源码。
        var pendingTableEntryRange: NSRange? {
            guard let anchor = pendingInitialAnchor,
                  case .tableCell = anchor.entryTarget,
                  let view, !view.sourceMode else { return nil }
            return NSRange(location: anchor.location, length: max(1, anchor.length))
        }
        var isSuppressingLayoutScroll: Bool { layoutSuppressionDepth > 0 }
        #if DEBUG
        /// 仅单测观测首屏定位触发次数，确认首轮样式完成前不会对无样式纯正文做无效跳动。
        private(set) var initialAnchorApplyCount = 0
        var inspectionLayoutSuppressionDepth: Int { layoutSuppressionDepth }
        var inspectionAwaitingInitialStyles: Bool { awaitingInitialStyles }
        #endif

        func detach() {
            view?.linkCompletion.close()
            view?.tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
            view?.finishComposition()
            task?.cancel(); task = nil; generation += 1
            outlineScrollTask?.cancel(); outlineScrollTask = nil
            formatContextTask?.cancel(); formatContextTask = nil; formatContextGeneration &+= 1
            document?.formatToolbarState.update(isComposing: false, isEditingTableCell: false)
            pendingListRefreshRange = nil
            knowledgeTask?.cancel()
            knowledgeKey = nil
            cancelPendingInitialAnchor()
            layoutSuppressionDepth = 0
            userLiveScrolling = false
            if let scrollObserver { NotificationCenter.default.removeObserver(scrollObserver); self.scrollObserver = nil }
            if let liveScrollObserver { NotificationCenter.default.removeObserver(liveScrollObserver); self.liveScrollObserver = nil }
            if let endLiveScrollObserver { NotificationCenter.default.removeObserver(endLiveScrollObserver); self.endLiveScrollObserver = nil }
            styling.reset()
            document?.hasPreparedDiagrams = false
            if document?.viewOwner === self {
                document?.onReload = nil
                document?.onClosing = nil; document?.onStateChange = nil
                document?.viewOwner = nil
            }
            view?.clearAttachedContent()
            view?.editingCoordinator = nil
            input = nil; blocks = []; preparedMath = []
            lastWidth = 0; lastFontSize = 0; lastBodyFont = nil; lastCodeFont = nil; lastIncreasedContrast = false
        }

        func update(_ input: NoteText) {
            let wasReadOnlySource = self.input?.readOnlySource == true
            let unlockedFromReadOnlySource = wasReadOnlySource && !input.readOnlySource
            let pathChanged = self.input?.path != input.path
            let changed = self.input?.vault != input.vault
                || self.input?.document !== input.document || (input.document == nil && self.input?.text != input.text)
            let tokenChanged = self.input?.refreshToken != input.refreshToken
            let fontChanged = self.input?.fontSize != input.fontSize
                || self.input?.bodyFont != input.bodyFont
                || self.input?.codeFont != input.codeFont
            if changed {
                view?.linkCompletion.close()
                view?.tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
                view?.finishComposition()
            }
            else if pathChanged { view?.linkCompletion.close() }
            if changed, self.input?.document?.viewOwner === self {
                self.input?.document?.onReload = nil
                self.input?.document?.onClosing = nil; self.input?.document?.onStateChange = nil
                self.input?.document?.viewOwner = nil
            }
            self.input = input
            input.document?.viewOwner = self
            guard let view else { return }
            view.representedPath = input.path
            view.representedFileKindOverride = input.document?.fileKind
            view.representedSyntaxLanguageOverride = input.document?.plainTextSyntaxLanguage
            view.isStandaloneDocument = input.document?.isStandalone ?? false
            let effectiveSourceMode = input.sourceMode && view.isMarkdownDocument
            let sourceModeChanged = !changed && view.sourceMode != effectiveSourceMode
            if changed {
                view.sourceMode = effectiveSourceMode
                styling.setSourceMode(effectiveSourceMode)
            } else if sourceModeChanged {
                view.setSourceMode(effectiveSourceMode)
            }
            if pathChanged && !changed { view.updateTypographyProjection(invalidate: true) }
            view.bodyFontSize = input.fontSize
            view.bodyFontFamily = input.bodyFont
            view.codeFontFamily = input.codeFont
            view.updateColumnInset()
            installScrollObserver(for: view)
            view.sourceStyling = styling
            view.editingCoordinator = self
            view.onPaneActivate = input.onActivate
            view.representedDocument = input.document.map(ObjectIdentifier.init)
            view.delegate = self; view.textStorage?.delegate = self; view.textLayoutManager?.delegate = self
            if changed || fontChanged || sourceModeChanged {
                view.font = (view.isPlainTextDocument || view.sourceMode)
                    ? PlainTextStyling.font(size: input.fontSize, codeFont: input.codeFont)
                    : AppFonts.bodyFont(family: input.bodyFont, size: input.fontSize)
            }
            if !changed && fontChanged && view.tableEditor.isActive {
                view.tableEditor.refreshActiveCellStyle()
            }
            view.isSelectable = true
            view.isEditable = computeIsEditable()
            input.document?.externalFormatLocked = input.knowledgeLocked
            input.document?.syncFormatToolbarLocks()
            if !view.isEditable { view.tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: false) }
            view.setAccessibilityLabel(view.isEditable ? L10n.string("Note") : L10n.string("Note, read-only"))
            if unlockedFromReadOnlySource && !changed && !loading, let document = input.document {
                if view.isEditable,
                   (document.pendingEditingEntryTarget != nil
                    || document.sourceAnchorViewportOffset != nil
                    || document.sourceSelectionLength > 0) {
                    let location = min(max(0, document.sourceAnchor), view.sourceUTF16Length)
                    let length = min(max(0, document.sourceSelectionLength), max(0, view.sourceUTF16Length - location))
                    let scroll = view.enclosingScrollView
                    let savedOrigin = scroll?.contentView.bounds.origin
                    suppressSelection = true
                    view.setSelectedRange(NSRange(location: location, length: length))
                    view.updateActiveEditingLineRanges(invalidate: true)
                    suppressSelection = false
                    if let scroll, let savedOrigin,
                       abs(scroll.contentView.bounds.origin.y - savedOrigin.y) > 0.25 {
                        scroll.contentView.scroll(to: savedOrigin)
                        scroll.reflectScrolledClipView(scroll.contentView)
                    }
                    view.applySourceHighlight(caret: location)
                    document.updateActiveHeading(for: location)
                }
                document.sourceAnchorViewportOffset = nil
                document.pendingEditingEntryTarget = nil
                if view.isEditable, let window = view.window, window.firstResponder === view {
                    view.updateInsertionPointStateAndRestartTimer(true)
                }
                scheduleFormatContextRefresh(immediate: true)
            }
            view.onWidthOrThemeChange = { [weak self] in
                guard let self else { return }
                self.scheduleStyles(force: true)
                self.schedule()
                if self.pendingInitialAnchor != nil && !self.appliedInitialAnchorOnce {
                    self.applyPendingInitialAnchorIfReady()
                }
            }
            #if DEBUG
            view.onFreshRender = { [weak self] in
                guard let self else { return }
                await self.input?.service.discardPrevious()
                for index in self.blocks.indices { self.blocks[index].previous = nil }
                self.schedule(force: true)
            }
            #endif
            view.onToggle = { [weak self] ordinal, id in self?.toggle(ordinal: ordinal, id: id) }
            view.onEditSource = { [weak self] ordinal in self?.editSource(ordinal) }
            view.onSourceRange = { [weak self] ordinal, range in self?.locateSource(ordinal, range: range) }
            view.onFocus = { [weak self] ordinal in self?.input?.onFocus?(ordinal) }
            view.onOpenLink = { [weak self] _, target, heading in
                self?.input?.openLink?(target, heading)
            }
            view.exportRequestProvider = { [weak self] ordinal in
                guard let self, let input = self.input,
                      let block = self.blocks.first(where: { $0.ordinal == ordinal }),
                      let prepared = block.prepared else { return nil }
                return DiagramExportRequest(prepared: prepared, note: input.path, ordinal: ordinal) {
                    try await Task.detached(priority: .userInitiated) {
                        try DiagramExport.renderSVG(prepared: prepared)
                    }.value
                }
            }
            view.onCompositionState = { [weak self, weak view] marked in
                if marked { view?.linkCompletion.close() }
                self?.document?.compositionChanged(marked)
                self?.handleCompositionStateChanged(marked)
            }
            view.onLinkCompletionState = { [weak self] active in self?.document?.linkCompletionChanged(active) }
            view.onCommandLink = { [weak self] position in
                guard let self, let input = self.input, let view = self.view else { return }
                let text = view.string
                let path = input.path
                let mask = SourceStyleMask(rawValue: self.styling.mask(at: position))
                if mask.contains(.wiki) {
                    Task { [weak self, weak view] in
                        let link = await Task.detached {
                            extractWikiLinkAtUtf16(text: text, utf16Offset: UInt64(position))
                        }.value
                        guard let link, let view, view.representedPath == path, view.string == text,
                              self?.input?.path == path else { return }
                        self?.input?.openLink?(link.target, link.heading)
                    }
                } else if mask.contains(.link) {
                    Task { [weak self, weak view] in
                        let hit = await Task.detached {
                            extractMarkdownLinkAtUtf16(text: text, utf16Offset: UInt64(position))
                        }.value
                        guard let hit, let view, view.representedPath == path, view.string == text,
                              self?.input?.path == path else { return }
                        self?.input?.openSourceLink?(hit.destination)
                    }
                }
            }
            view.onCommit = { [weak self] in self?.textDidChange(Notification(name: NSText.didChangeNotification)) }
            input.document?.onReload = { [weak self] text in self?.reload(text, preserve: true) }
            input.document?.onClosing = { [weak view] in
                view?.tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
                view?.isEditable = false
            }
            input.document?.onStateChange = { [weak self, weak view] in
                guard let self, let view else { return }
                view.isSelectable = true
                view.isEditable = self.computeIsEditable()
                view.setAccessibilityLabel(view.isEditable ? L10n.string("Note") : L10n.string("Note, read-only"))
                document?.syncFormatToolbarLocks()
                if !view.isEditable {
                    view.tableEditor.endSession(commit: true, moveCaretTo: nil, restoreFocus: false)
                }
            }
            if changed {
                styling.reset()
                cancelPendingInitialAnchor()
                generation += 1; task?.cancel(); blocks = []; preparedMath = []
                formatContextTask?.cancel(); formatContextTask = nil; formatContextGeneration &+= 1
                input.document?.formatToolbarState.update(isComposing: false, isEditingTableCell: false)
                lastWidth = 0; lastFontSize = 0; lastBodyFont = nil; lastCodeFont = nil; lastIncreasedContrast = false
                suppressSelection = true; view.clearAttachedContent(); view.install([]); suppressSelection = false
                syncPreparedDiagrams()
                if let document = input.document {
                    loading = true; view.isEditable = false; view.diagramPending = true
                    let token = generation
                    task = Task { [weak self] in
                        do {
                            // 同一修订号的初始正文已加载；避免等待大纲队列后重复复制全文。
                            let text: String
                            if document.textRevision == document.revision { text = document.text }
                            else { text = try await document.io.perform { try $0.snapshot().text } }
                            guard let self, !Task.isCancelled, token == generation else { return }
                            loading = false
                            reload(text, preserve: false)
                        } catch {
                            guard let self, !Task.isCancelled, token == generation else { return }
                            loading = false
                            self.view?.isSelectable = true
                            let editable = self.computeIsEditable()
                            self.view?.isEditable = editable
                            self.view?.setAccessibilityLabel(editable ? L10n.string("Note") : L10n.string("Note, read-only"))
                            self.view?.diagramIssue = String(describing: error)
                            self.view?.diagramPending = false
                        }
                    }
                } else { reload(input.text, preserve: false) }
            } else {
                // 仅路径或字体变化：保持正文、撤销栈、选区与滚动位置，刷新受影响样式与媒体缓存。
                scheduleStyles(force: pathChanged || fontChanged)
                if pathChanged || tokenChanged || fontChanged { schedule(force: true) } else { schedule() }
            }
        }
        private func reload(_ text: String, preserve: Bool) {
            guard let view else { return }
            let selection = view.selectedRange()
            let origin = view.enclosingScrollView?.contentView.bounds.origin ?? .zero
            pendingListRefreshRange = nil
            knowledgeTask?.cancel()
            knowledgeKey = nil
            appliedKnowledgeKey = nil
            editingEmbeds = []
            cancelPendingInitialAnchor()
            suppress = true; suppressSelection = true
            view.clearAttachedContent()
            view.install([])
            blocks = []; preparedMath = []
            view.editingTypography = EditingTypography()
            view.collapsedTypography = []
            view.updateProjectionRanges()
            syncPreparedDiagrams()
            if preserve { styling.reset() }
            view.string = text; view.sourceUTF16Length = view.textStorage?.length ?? 0
            view.undoManager?.removeAllActions()
            view.setSelectedRange(NSRange(location: preserve ? min(selection.location, view.sourceUTF16Length) : 0,
                                          length: preserve ? min(selection.length, max(0, view.sourceUTF16Length - selection.location)) : 0))
            view.enclosingScrollView?.contentView.scroll(to: preserve ? origin : CGPoint(x: 0, y: view.minScrollY))
            view.updateActiveEditingLineRanges(invalidate: false)
            suppress = false; suppressSelection = false
            view.isSelectable = true
            view.isEditable = computeIsEditable()
            view.setAccessibilityLabel(view.isEditable ? L10n.string("Note") : L10n.string("Note, read-only"))
            if !preserve, let document,
               (document.sourceSelectionLength > 0 || document.sourceAnchor > 0
                || document.sourceAnchorViewportOffset != nil || document.pendingEditingEntryTarget != nil) {
                let preservedOffset = document.sourceAnchorViewportOffset
                let entryTarget = view.sourceMode ? .prose : (document.pendingEditingEntryTarget ?? .prose)
                document.sourceAnchorViewportOffset = nil
                document.pendingEditingEntryTarget = nil
                let location = min(max(0, document.sourceAnchor), view.sourceUTF16Length)
                let length = min(max(0, document.sourceSelectionLength), max(0, view.sourceUTF16Length - location))
                pendingInitialAnchor = PendingInitialAnchor(
                    location: location,
                    length: length,
                    viewportOffset: preservedOffset,
                    entryTarget: entryTarget
                )
                awaitingInitialStyles = view.sourceUTF16Length > 0
                awaitingInitialMedia = !view.sourceMode && !view.isPlainTextDocument
                appliedInitialAnchorOnce = false
                lastAnchorScrollY = nil
                initialAnchorToken += 1
                #if DEBUG
                initialAnchorApplyCount = 0
                #endif
                applyingInitialAnchor = true
                suppressSelection = true
                view.setSelectedRange(NSRange(location: location, length: length))
                view.updateActiveEditingLineRanges(invalidate: false)
                suppressSelection = false
                applyingInitialAnchor = false
                if !awaitingInitialStyles {
                    applyPendingInitialAnchorIfReady()
                }
            } else if !preserve {
                document?.sourceAnchorViewportOffset = nil
                document?.pendingEditingEntryTarget = nil
            }
            schedule(force: true)
            scheduleStyles(force: true)
            scheduleFormatContextRefresh(immediate: true)
            if !preserve, let pending = document?.pendingLineReveal {
                revealLineRange(pending)
            }
        }

        /// 将目标 1-based 行区间精准滚入可视区并展示柔和短时行高亮（绝不修改文档内容或置脏）。
        func revealLineRange(_ reveal: SourceLineReveal) {
            guard let view else { return }
            if loading {
                document?.pendingLineReveal = reveal
                return
            }
            let text = view.string
            let computed = SourceLineUtilities.utf16Range(for: reveal, in: text)
            document?.pendingLineReveal = nil
            #if DEBUG
            document?.lastRevealedLineRange = computed.clampedStartLine...computed.clampedEndLine
            #endif
            document?.sourceAnchor = computed.range.location
            document?.sourceSelectionLength = 0
            document?.sourceAnchorViewportOffset = nil
            document?.updateActiveHeading(for: computed.range.location)
            guard view.window != nil else {
                document?.pendingLineReveal = reveal
                return
            }
            let targetViewportOffset = max(60, min(160, view.effectiveVisibleRect.height * 0.25))
            view.revealCharacter(at: computed.range.location, length: 0, alignTop: false, viewportOffset: targetViewportOffset)
            view.flashLineHighlight(displayRange: computed.range)
        }
        private func computeIsEditable() -> Bool {
            guard let input, let document = input.document else { return false }
            return !loading
                && !document.isClosingTab
                && !input.readOnlySource
                && document.readOnlyReason == nil
                && document.issue != .recovery
                && !document.knowledgeRenameLocked
                && !input.knowledgeLocked
        }

        func textView(
            _ textView: NSTextView,
            shouldChangeTextIn affectedCharRange: NSRange,
            replacementString: String?
        ) -> Bool {
            if suppress { return true }
            guard let view, view.isEditable, input?.readOnlySource != true else {
                return false
            }
            if !pendingEditMayTouchRichSyntax, let storage = view.textStorage {
                if let replacementString, Self.containsRichBlockSyntax(replacementString) {
                    pendingEditMayTouchRichSyntax = true
                } else if affectedCharRange.length > 0,
                          affectedCharRange.location >= 0,
                          NSMaxRange(affectedCharRange) <= storage.length {
                    let removed = storage.mutableString.substring(with: affectedCharRange)
                    if Self.containsRichBlockSyntax(removed) {
                        pendingEditMayTouchRichSyntax = true
                    } else if affectedCharRange.location > 0 || NSMaxRange(affectedCharRange) < storage.length {
                        let ns: NSString = storage.mutableString
                        let beforeIsTrigger = affectedCharRange.location > 0
                            && Self.isRichBlockTriggerUnit(ns.character(at: affectedCharRange.location - 1))
                        let afterIsTrigger = NSMaxRange(affectedCharRange) < ns.length
                            && Self.isRichBlockTriggerUnit(ns.character(at: NSMaxRange(affectedCharRange)))
                        if beforeIsTrigger && afterIsTrigger {
                            pendingEditMayTouchRichSyntax = true
                        }
                    }
                }
            }
            return true
        }

        private static func isRichBlockTriggerUnit(_ unit: unichar) -> Bool {
            switch unit {
            case 0x60, // `
                 0x7E, // ~
                 0x7C, // |
                 0x21, // !
                 0x24, // $
                 0x5B, // [
                 0x5D, // ]
                 0x28, // (
                 0x29, // )
                 0x3C, // <
                 0x5C: // \
                true
            default:
                false
            }
        }

        private static func containsRichBlockSyntax(_ text: String) -> Bool {
            text.utf16.contains(where: isRichBlockTriggerUnit)
        }

        /// 阅读态只读源码下双击正文原位平滑切入编辑态：按点击位置计算安全 UTF-16 偏移（避开低代理项）与视口偏移。
        @discardableResult
        func handleReadOnlySourceDoubleClick(_ event: NSEvent) -> Bool {
            guard let view, !view.isEmbedded, !view.compositionActive,
                  let input, input.readOnlySource, !loading,
                  let openSourceEntry = input.openSourceEntry else { return false }
            let point = view.convert(event.locationInWindow, from: nil)
            let insertion = view.characterIndexForInsertion(at: point)
            guard insertion != NSNotFound else { return false }
            let sourceText: NSString = view.textStorage?.mutableString ?? (view.string as NSString)
            let limit = min(view.sourceUTF16Length, sourceText.length)
            var clampedStart = min(max(0, insertion), limit)
            if clampedStart > 0, clampedStart < limit {
                let unit = sourceText.character(at: clampedStart)
                if unit >= 0xDC00 && unit <= 0xDFFF {
                    clampedStart -= 1
                }
            }
            let viewportOffset = view.viewportOffsetForCharacter(at: clampedStart)
                ?? (clampedStart > 0 ? view.viewportOffsetForCharacter(at: clampedStart - 1) : nil)
            openSourceEntry(clampedStart, 0, viewportOffset, .prose)
            return true
        }

        func didMoveToWindow() {
            guard let view, view.window != nil else { return }
            if !loading && view.hasSettledContentWidth && lastWidth == 0 {
                schedule(force: true)
            }
            if !loading, document?.pendingLineReveal != nil {
                let token = initialAnchorToken
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.initialAnchorToken == token,
                          let currentPending = self.document?.pendingLineReveal else { return }
                    self.revealLineRange(currentPending)
                }
            }
            applyPendingInitialAnchorIfReady()
            guard pendingInitialAnchor != nil else { return }
            let token = initialAnchorToken
            DispatchQueue.main.async { [weak self] in
                guard let self, self.initialAnchorToken == token, self.pendingInitialAnchor != nil else { return }
                self.applyPendingInitialAnchorIfReady()
            }
        }
        func beginLayoutScrollSuppression() {
            layoutSuppressionDepth += 1
        }
        func endLayoutScrollSuppression() {
            layoutSuppressionDepth = max(0, layoutSuppressionDepth - 1)
        }
        func willApplyStyles() {
            beginLayoutScrollSuppression()
        }
        func didApplyStyles(markInitialReady: Bool = true) {
            endLayoutScrollSuppression()
            if markInitialReady {
                markInitialStylesReady()
            }
        }
        func markInitialStylesReady() {
            guard pendingInitialAnchor != nil else { return }
            awaitingInitialStyles = false
            applyPendingInitialAnchorIfReady()
        }
        func userDidInteract() {
            interactionGeneration &+= 1
            cancelPendingInitialAnchor()
        }
        private func cancelPendingInitialAnchor() {
            pendingInitialAnchor = nil
            awaitingInitialStyles = false
            awaitingInitialMedia = false
            appliedInitialAnchorOnce = false
            lastAnchorScrollY = nil
            initialAnchorToken += 1
        }

        func enterSourceModeCleanup() {
            generation += 1
            task?.cancel()
            task = nil
            blocks = []
            preparedMath = []
            lastWidth = 0
            lastFontSize = 0
            lastIncreasedContrast = false
            knowledgeTask?.cancel()
            knowledgeKey = nil
            appliedKnowledgeKey = nil
            editingEmbeds = []
            cancelPendingInitialAnchor()
            styling.invalidateTypography()
            document?.hasPreparedDiagrams = false
            view?.diagramPending = false
            scheduleFormatContextRefresh(immediate: true)
        }

        func exitSourceModeRefresh(caret: NSRange, viewportOffset: CGFloat?, restoreSelection: Bool = true) {
            generation += 1
            task?.cancel()
            task = nil
            blocks = []
            preparedMath = []
            lastWidth = 0
            lastFontSize = 0
            lastIncreasedContrast = false
            knowledgeTask?.cancel()
            knowledgeKey = nil
            appliedKnowledgeKey = nil
            editingEmbeds = []
            styling.invalidateTypography()
            if let view, viewportOffset != nil {
                let location = min(max(0, caret.location), view.sourceUTF16Length)
                let length = min(max(0, caret.length), max(0, view.sourceUTF16Length - location))
                pendingInitialAnchor = PendingInitialAnchor(
                    location: location,
                    length: length,
                    viewportOffset: viewportOffset,
                    entryTarget: .prose,
                    restoreSelection: restoreSelection
                )
                awaitingInitialStyles = view.sourceUTF16Length > 0
                awaitingInitialMedia = !view.sourceMode && !view.isPlainTextDocument
                appliedInitialAnchorOnce = false
                lastAnchorScrollY = nil
                initialAnchorToken += 1
            } else {
                cancelPendingInitialAnchor()
            }
            scheduleStyles(force: true)
            schedule(force: true)
            scheduleFormatContextRefresh(immediate: true)
        }
        private func applyPendingInitialAnchorIfReady() {
            guard let anchor = pendingInitialAnchor, let view, !loading, !view.compositionActive,
                  !applyingInitialAnchor else { return }
            // 等待首轮样式就绪后再一次性对齐，避免先按无样式纯正文跳动再二次重排。
            guard !awaitingInitialStyles else { return }
            guard view.window != nil, view.hasSettledContentWidth,
                  let scroll = view.enclosingScrollView, scroll.contentView.bounds.height > 1 else { return }
            applyingInitialAnchor = true
            suppressSelection = true
            defer {
                suppressSelection = false
                applyingInitialAnchor = false
            }
            let location = min(max(0, anchor.location), view.sourceUTF16Length)
            let length = min(max(0, anchor.length), max(0, view.sourceUTF16Length - location))
            let selectionRange = NSRange(location: location, length: length)
            if anchor.restoreSelection {
                view.setSelectedRange(selectionRange)
            }
            view.updateTypographyProjection(invalidate: true)
            view.updateActiveEditingLineRanges(invalidate: true)
            // 块级源码切入（如阅读态双击 Mermaid 或点节点跳源码）需同步展开对应 Mermaid 源码块。
            if anchor.entryTarget == .sourceBlock, !view.sourceMode, !awaitingInitialMedia, !view.blocks.isEmpty {
                let targetExpanded = Set(view.blocks.filter { block in
                    length == 0 ? NSLocationInRange(location, block.range)
                        : NSIntersectionRange(selectionRange, block.range).length > 0
                }.map(\.ordinal))
                if !targetExpanded.isEmpty, !targetExpanded.isSubset(of: view.expanded) {
                    view.expanded.formUnion(targetExpanded)
                    view.install(view.blocks)
                }
            }
            // 阅读态双击表格单元格：在首轮媒体落稳后直接定位目标单元格并激活原位格内编辑，全程不退回管道符源码。
            if case let .tableCell(row, column) = anchor.entryTarget, !view.sourceMode, !awaitingInitialMedia {
                let tableMatch: (index: Int, media: MediaView)? = {
                    for (idx, item) in view.mediaBlocks.enumerated() where idx < view.mediaViews.count {
                        guard !item.prepared.block.columns.isEmpty else { continue }
                        if NSLocationInRange(location, item.range)
                            || (length > 0 && NSIntersectionRange(selectionRange, item.range).length > 0)
                            || location == NSMaxRange(item.range) {
                            return (idx, view.mediaViews[idx])
                        }
                    }
                    return nil
                }()
                if let (idx, mediaView) = tableMatch {
                    let tableLoc = view.mediaBlocks[idx].range.location
                    let clip = scroll.contentView
                    let defaultTopPadding = min(40, max(16, clip.bounds.height * 0.08))
                    let canvas = mediaView.tableCanvas
                    let clampedRow = canvas.map { min(max(0, row), max(0, $0.heights.count - 1)) } ?? 0
                    let clampedCol = canvas.map { min(max(0, column), max(0, $0.columns.count - 1)) } ?? 0
                    let cellLocal = canvas?.cellFrame(row: clampedRow, column: clampedCol) ?? .zero
                    for _ in 0..<3 {
                        _ = view.characterLineRect(at: tableLoc, ensureLayout: true)
                        view.needsLayout = true
                        view.layoutSubtreeIfNeeded()
                        guard let tableRect = view.characterLineRect(at: tableLoc, ensureLayout: false)
                                ?? view.characterLineRect(at: tableLoc, ensureLayout: true),
                              !tableRect.isEmpty else { break }
                        let cellMinY = tableRect.minY + cellLocal.minY
                        let cellHeight = cellLocal.height > 0 ? cellLocal.height : tableRect.height
                        let minY = view.minScrollY
                        let maxY = view.maxScrollY
                        let viewportHeight = view.effectiveVisibleRect.height
                        let desiredOffset = anchor.viewportOffset.map {
                            DiagramTextView.clampedViewportOffset($0, targetHeight: cellHeight, viewportHeight: viewportHeight)
                        } ?? defaultTopPadding
                        let desiredY = min(maxY, max(minY, cellMinY - desiredOffset - view.scrollTopInset))
                        if abs(clip.bounds.origin.y - desiredY) <= 0.25 { break }
                        clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: desiredY))
                        scroll.reflectScrolledClipView(clip)
                    }
                    view.needsLayout = true
                    view.layoutSubtreeIfNeeded()
                    view.tableEditor.beginEditing(mediaView: mediaView, row: row, column: column)
                    if view.tableEditor.isActive {
                        if let cellOffset = anchor.viewportOffset, let canvas = mediaView.tableCanvas,
                           let activeCoord = view.tableEditor.session?.activeCell {
                            view.layoutSubtreeIfNeeded()
                            let activeRectInCanvas = canvas.cellFrame(row: activeCoord.row, column: activeCoord.column)
                            let activeRectInHost = view.convert(activeRectInCanvas, from: canvas)
                            if !activeRectInHost.isEmpty {
                                let clampedOffset = DiagramTextView.clampedViewportOffset(
                                    cellOffset,
                                    targetHeight: activeRectInHost.height,
                                    viewportHeight: view.effectiveVisibleRect.height
                                )
                                let minY = view.minScrollY
                                let maxY = view.maxScrollY
                                let desiredY = min(maxY, max(minY, activeRectInHost.minY - clampedOffset - view.scrollTopInset))
                                if abs(clip.bounds.origin.y - desiredY) > 0.25 {
                                    clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: desiredY))
                                    scroll.reflectScrolledClipView(clip)
                                    view.tableEditor.repositionActionBar()
                                }
                            }
                        }
                        view.applySourceHighlight(caret: location)
                        document?.updateActiveHeading(for: location)
                        scheduleFormatContextRefresh(immediate: true)
                        appliedInitialAnchorOnce = true
                        #if DEBUG
                        initialAnchorApplyCount += 1
                        #endif
                        pendingInitialAnchor = nil
                        lastAnchorScrollY = nil
                        return
                    }
                }
                // 不可原位编辑（只读或无法解析）时安全降级为定位到表格源行并零跳动。
                pendingInitialAnchor = nil
                lastAnchorScrollY = nil
                view.updateMediaProjection()
                view.revealCharacter(
                    at: location,
                    length: length,
                    alignTop: anchor.viewportOffset == nil,
                    viewportOffset: anchor.viewportOffset
                )
                view.applySourceHighlight(caret: location)
                document?.updateActiveHeading(for: location)
                scheduleFormatContextRefresh(immediate: true)
                appliedInitialAnchorOnce = true
                #if DEBUG
                initialAnchorApplyCount += 1
                #endif
                return
            }
            if anchor.restoreSelection {
                view.revealCharacter(
                    at: location,
                    length: length,
                    alignTop: anchor.viewportOffset == nil,
                    viewportOffset: anchor.viewportOffset
                )
                view.applySourceHighlight(caret: location)
                document?.updateActiveHeading(for: location)
            } else if let offset = anchor.viewportOffset {
                view.restoreViewportAnchor(location: location, offset: offset)
                view.applySourceHighlight(caret: view.selectedRange().location)
            }
            scheduleFormatContextRefresh(immediate: true)
            appliedInitialAnchorOnce = true
            #if DEBUG
            initialAnchorApplyCount += 1
            #endif
            lastAnchorScrollY = scroll.contentView.bounds.origin.y
            if !awaitingInitialStyles && !awaitingInitialMedia {
                pendingInitialAnchor = nil
                lastAnchorScrollY = nil
            }
        }
        /// 异步安装图表或媒体前采集当前可视区稳定正文行相对视口顶部的垂直偏移。
        private func captureVisibleAnchor(in view: DiagramTextView, excluding ranges: [NSRange]) -> (location: Int, offset: CGFloat)? {
            guard !userLiveScrolling else { return nil }
            return view.visibleViewportAnchor(excluding: ranges)
        }
        /// 图表或媒体安装引起前文高度变化后，单帧同步按 deltaY 补偿滚动偏移，钉住当前可视行。
        private func restoreVisibleAnchor(_ anchor: (location: Int, offset: CGFloat), in view: DiagramTextView) {
            guard !userLiveScrolling else { return }
            view.restoreViewportAnchor(location: anchor.location, offset: anchor.offset)
        }

        /// 供单个异步媒体/内嵌卡片高度变化时在编辑态复用可见锚点补偿，保护用户主动滚动并避免与批量布局重复。
        func captureMediaLayoutAnchor(excluding ranges: [NSRange]) -> (location: Int, offset: CGFloat)? {
            guard let view, !loading, !userLiveScrolling, !isSuppressingLayoutScroll,
                  pendingInitialAnchor == nil else { return nil }
            return captureVisibleAnchor(in: view, excluding: ranges)
        }

        func restoreMediaLayoutAnchor(_ anchor: (location: Int, offset: CGFloat)) {
            guard let view, !loading, !userLiveScrolling else { return }
            beginLayoutScrollSuppression()
            defer { endLayoutScrollSuppression() }
            restoreVisibleAnchor(anchor, in: view)
        }
        private struct KnowledgeKey: Equatable {
            let document: ObjectIdentifier
            let revision: UInt64
            let path: String
            let version: Int
        }

        private var knowledgeKey: KnowledgeKey?
        private var knowledgeTask: Task<Void, Never>?
        private var editingEmbeds: [ResolvedLinkInfo] = []
        private var appliedKnowledgeKey: KnowledgeKey?

        func scheduleStyles(force: Bool = false) {
            guard !loading, let view, let input else { return }
            styling.schedule(
                view: view,
                document: document,
                size: input.fontSize,
                bodyFont: input.bodyFont,
                codeFont: input.codeFont,
                force: force
            )
            updateUnresolvedLinks(input, in: view)
        }

        private func updateUnresolvedLinks(_ input: NoteText, in view: DiagramTextView) {
            guard !view.compositionActive, view.isLivePreviewDocument, let document = input.document,
                  let handle = input.knowledgeHandle else {
                knowledgeTask?.cancel()
                knowledgeKey = nil
                appliedKnowledgeKey = nil
                editingEmbeds = []
                styling.updateUnresolved([], in: view)
                return
            }
            let key = KnowledgeKey(document: ObjectIdentifier(document), revision: document.revision,
                                   path: input.path, version: input.knowledgeVersion)
            guard key != knowledgeKey else { return }
            knowledgeKey = key
            knowledgeTask?.cancel()
            let io = document.io
            knowledgeTask = Task { [weak self, weak view] in
                let text = try? await io.perform { try $0.initial().text }
                guard !Task.isCancelled, let text else { return }
                let markup = await Task.detached {
                    guard text.contains("[[") else { return ([NSRange](), [ResolvedLinkInfo]()) }
                    let links = handle.knowledgeMarkup(path: key.path, text: text).links
                    let missing = links.compactMap { link -> NSRange? in
                        guard !link.inDiagram, !link.attachment, link.resolvedPath == nil else { return nil }
                        return NSRange(location: Int(link.startUtf16), length: Int(link.lengthUtf16))
                    }
                    return (missing.sorted { $0.location < $1.location },
                            links.filter { $0.embed && !$0.attachment && !$0.inDiagram })
                }.value
                guard !Task.isCancelled, let self, let view, self.knowledgeKey == key else { return }
                if view.compositionActive { self.knowledgeKey = nil; return }
                self.appliedKnowledgeKey = key
                self.editingEmbeds = markup.1
                self.styling.updateUnresolved(markup.0, in: view)
                self.installEditingEmbeds(in: view)
            }
        }

        private func installEditingEmbeds(in view: DiagramTextView) {
            guard let input, let handle = input.knowledgeHandle, let key = appliedKnowledgeKey,
                  key == knowledgeKey, key.revision == input.document?.revision, !editingEmbeds.isEmpty else { return }
            let dark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            for (item, media) in zip(view.mediaBlocks, view.mediaViews) {
                guard item.prepared.block.imageWiki, item.prepared.reason.hasPrefix("embed."),
                      let link = editingEmbeds.first(where: {
                          let start = Int($0.startUtf16)
                          return NSIntersectionRange(item.range, NSRange(location: start, length: Int($0.lengthUtf16))).length > 0
                      }) else { continue }
                let request = EmbedRequest(source: input.path, target: link.target, heading: link.heading,
                                           alias: link.alias, ancestors: [input.path], depth: 0,
                                           handle: handle, vault: input.vault, width: view.layoutContentWidth,
                                           size: input.fontSize, dark: dark, service: input.service,
                                           mathService: input.mathService, knowledgeVersion: input.knowledgeVersion,
                                           bodyFont: input.bodyFont, codeFont: input.codeFont)
                media.installEmbed(request,
                    open: { [weak self] path, heading in self?.input?.openResolvedLink?(path, heading) },
                    showTag: { [weak self] tag in self?.input?.showTag?(tag) })
            }
        }

        func textStorage(_ storage: NSTextStorage, didProcessEditing editedMask: NSTextStorageEditActions,
                         range editedRange: NSRange, changeInLength delta: Int) {
            guard !suppress, editedMask.contains(.editedCharacters), let view else { return }
            cancelPendingInitialAnchor()
            let replacement = storage.attributedSubstring(from: editedRange).string
            let original = NSRange(location: editedRange.location, length: editedRange.length - delta)
            if Self.containsRichBlockSyntax(replacement)
                || view.undoManager?.isUndoing == true
                || view.undoManager?.isRedoing == true {
                pendingEditMayTouchRichSyntax = true
            }
            document?.edited(range: original, replacement: replacement)
            view.sourceUTF16Length = storage.length
            styling.shift(for: original, delta: delta)
            view.shiftBlocks(for: original, delta: delta)
            blocks = view.blocks
            syncPreparedDiagrams()
            if view.isLivePreviewDocument {
                recordPendingListRefresh(in: storage.mutableString, original: original, editedRange: editedRange, delta: delta)
            }
            scheduleStyles()
            generation += 1; task?.cancel()
            if !view.compositionActive { view.diagramPending = true }
            // TextKit 2 的原生撤销也可能只发文本存储通知；在事务结束后统一重排。
            if !changeScheduled {
                changeScheduled = true
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    changeScheduled = false
                    textDidChange(Notification(name: NSText.didChangeNotification))
                }
            }
        }
        private func recordPendingListRefresh(in documentText: NSString, original: NSRange, editedRange: NSRange, delta: Int) {
            let limit = documentText.length
            if let existing = pendingListRefreshRange {
                let shifted = LivePreviewProjection.shift([existing], for: original, delta: delta, limit: limit).first
                pendingListRefreshRange = shifted.flatMap { $0.length > 0 ? $0 : nil }
            }
            if let follow = MacTypography.followingListBlockRange(
                in: documentText,
                after: editedRange,
                styling: styling,
                includeEditedStartLine: editedRange.length == 0
            ) {
                if let existing = pendingListRefreshRange {
                    pendingListRefreshRange = NSUnionRange(existing, follow)
                } else {
                    pendingListRefreshRange = follow
                }
            }
        }
        private func flushPendingListRefresh(in view: DiagramTextView) {
            guard let pending = pendingListRefreshRange else { return }
            pendingListRefreshRange = nil
            guard view.isLivePreviewDocument, !view.compositionActive,
                  let storage = view.textStorage, let diagramStorage = view.diagramStorage,
                  storage.length > 0 else { return }
            let start = min(max(0, pending.location), storage.length)
            let end = min(max(start, NSMaxRange(pending)), storage.length)
            let clamped = NSRange(location: start, length: end - start)
            guard clamped.length > 0 else { return }
            diagramStorage.performEditingTransaction {
                storage.edited(.editedAttributes, range: clamped, changeInLength: 0)
            }
            view.needsLayout = true
            view.needsDisplay = true
        }
        func textDidChange(_ notification: Notification) {
            guard !suppress, let view else { return }
            document?.compositionChanged(view.compositionActive)
            guard !view.compositionActive else { return }
            flushPendingListRefresh(in: view)
            view.linkCompletion.update(view: view, handle: input?.knowledgeHandle, edited: true)
            selectionChanged()
            scheduleStyles()
            schedule(force: true, debounce: true)
        }
        func textViewDidChangeSelection(_ notification: Notification) {
            guard !suppressSelection, !suppress, !loading, view?.compositionActive == false else { return }
            if let anchor = pendingInitialAnchor, !applyingInitialAnchor, let view {
                let expected = NSRange(location: min(anchor.location, view.sourceUTF16Length),
                                       length: min(anchor.length, max(0, view.sourceUTF16Length - min(anchor.location, view.sourceUTF16Length))))
                if view.selectedRange() != expected { cancelPendingInitialAnchor() }
            }
            if let view { view.linkCompletion.update(view: view, handle: input?.knowledgeHandle, edited: false) }
            selectionChanged()
        }
        private func selectionChanged() {
            guard let view, !view.compositionActive else { return }
            view.updateMediaProjection()
            suppressSelection = true
            view.updateEditingMathProjection()
            view.updateTypographyProjection(invalidate: true)
            view.updateActiveEditingLineRanges(invalidate: true)
            suppressSelection = false
            let selections = view.selectedRanges.map(\.rangeValue)
            let expanded = Set(view.blocks.filter { block in
                selections.contains { selection in
                    selection.length == 0 ? NSLocationInRange(selection.location, block.range)
                        : NSIntersectionRange(selection, block.range).length > 0
                }
            }.map(\.ordinal))
            if expanded != view.expanded {
                suppressSelection = true; view.expanded = expanded; view.install(view.blocks); suppressSelection = false
            }
            view.applySourceHighlight(caret: selections.first?.location ?? NSNotFound)
            if let caret = selections.first?.location, caret != NSNotFound {
                document?.updateActiveHeading(for: caret)
            }
            scheduleFormatContextRefresh(immediate: false)
        }

        func selectionChangedFromFormatAction() {
            selectionChanged()
            scheduleFormatContextRefresh(immediate: true)
        }

        func handleCompositionStateChanged(_ marked: Bool) {
            if marked {
                formatContextTask?.cancel()
                formatContextTask = nil
                formatContextGeneration &+= 1
                document?.formatToolbarState.update(isComposing: true)
            } else {
                document?.formatToolbarState.update(isComposing: false)
                scheduleFormatContextRefresh(immediate: true)
            }
        }

        /// 独立查询入口：用不可变值构造表格覆盖副本，规避 Swift 6.4 Release 优化器在异步闭包内
        /// 条件就地改写 21 字节结构体尾部字段时的误删写（DSE）问题。
        @inline(never)
        private nonisolated static func queryFormatContext(
            text: String,
            selectionStart: UInt64,
            selectionEnd: UInt64,
            isTableCell: Bool
        ) -> MarkdownFormatContext {
            let raw = markdownFormatContext(
                text: text,
                selectionStart: selectionStart,
                selectionEnd: selectionEnd
            )
            guard isTableCell else { return raw }
            return MarkdownFormatContext(
                headingLevel: raw.headingLevel,
                bold: raw.bold,
                italic: raw.italic,
                strikethrough: raw.strikethrough,
                highlight: raw.highlight,
                inlineCode: raw.inlineCode,
                inlineMath: raw.inlineMath,
                link: raw.link,
                wikilink: raw.wikilink,
                unorderedList: raw.unorderedList,
                orderedList: raw.orderedList,
                taskList: raw.taskList,
                blockquote: raw.blockquote,
                callout: raw.callout,
                codeBlock: false,
                mathBlock: false,
                table: true,
                diagram: false,
                frontmatter: false,
                formattingDisabled: false,
                blockFormattingDisabled: true
            )
        }

        /// 后台合并防抖查询光标格式上下文：避免在主线程解析 1 MiB 长文拖慢切行预算，
        /// IME 组合态期间完全冻结查询并即时禁用工具栏，结果回主线程前校验版本与选区防脏写。
        func scheduleFormatContextRefresh(immediate: Bool = false) {
            formatContextTask?.cancel()
            formatContextTask = nil
            formatContextGeneration &+= 1
            guard let view, let document else { return }

            let tableActive = !view.isReading && view.tableEditor.isActive
            let composing = view.compositionActive || (tableActive && view.tableEditor.isComposing)
            let locked = document.readOnlyReason != nil
                || document.issue == .recovery
                || document.knowledgeRenameLocked
                || (input?.knowledgeLocked == true)
                || loading
                || !view.isEditable

            document.formatToolbarState.update(
                isComposing: composing,
                isEditingTableCell: tableActive,
                isReadOnlyOrLocked: locked
            )

            guard !loading, !composing, !view.isReading, view.isMarkdownDocument else {
                if !view.isMarkdownDocument {
                    document.formatToolbarState.update(context: .empty)
                }
                return
            }

            let token = formatContextGeneration
            let expectedDocID = ObjectIdentifier(document)

            formatContextTask = Task { @MainActor [weak self, weak view, weak document] in
                if !immediate {
                    do {
                        try await Task.sleep(for: .milliseconds(40))
                    } catch {
                        return
                    }
                }
                guard !Task.isCancelled,
                      let self,
                      let view,
                      let document,
                      self.formatContextGeneration == token,
                      self.view === view,
                      self.document === document,
                      view.representedDocument == expectedDocID,
                      !self.loading,
                      !view.isReading,
                      view.isMarkdownDocument else { return }

                let isTableCell = view.tableEditor.isActive
                let isComposingNow = view.compositionActive || (isTableCell && view.tableEditor.isComposing)
                guard !isComposingNow else {
                    document.formatToolbarState.update(isComposing: true)
                    return
                }

                let snapshotText: String
                let snapshotSelection: NSRange
                let snapshotRevision = document.revision
                let snapshotLength: Int
                let selStart: UInt64
                let selEnd: UInt64
                if isTableCell {
                    snapshotText = view.tableEditor.cellEditor.string
                    snapshotSelection = view.tableEditor.cellEditor.selectedRange()
                    snapshotLength = (snapshotText as NSString).length
                    selStart = UInt64(min(max(0, snapshotSelection.location), snapshotLength))
                    selEnd = UInt64(min(max(Int(selStart), NSMaxRange(snapshotSelection)), snapshotLength))
                } else {
                    snapshotSelection = view.selectedRange()
                    let backing: NSString = view.textStorage?.mutableString ?? (view.string as NSString)
                    snapshotLength = backing.length
                    let window = BoundedMarkdownContextWindow.extract(
                        from: backing,
                        targetRange: snapshotSelection,
                        styling: view.sourceStyling,
                        editingTypography: view.editingTypography,
                        diagramRanges: view.blocks.map(\.range),
                        mathBlockRanges: view.editingMathBlocks.map(\.paragraphRange)
                    )
                    snapshotText = window.text
                    let windowLen = (window.text as NSString).length
                    selStart = UInt64(min(max(0, window.localRange.location), windowLen))
                    selEnd = UInt64(min(max(Int(selStart), NSMaxRange(window.localRange)), windowLen))
                }

                #if DEBUG
                self.formatContextQueryCount += 1
                self.lastFormatContextWindowUTF16Length = (snapshotText as NSString).length
                #endif

                let computed = await Task.detached(priority: .userInitiated) {
                    Self.queryFormatContext(
                        text: snapshotText,
                        selectionStart: selStart,
                        selectionEnd: selEnd,
                        isTableCell: isTableCell
                    )
                }.value

                guard !Task.isCancelled,
                      self.formatContextGeneration == token,
                      self.view === view,
                      self.document === document,
                      view.representedDocument == expectedDocID,
                      !self.loading,
                      !view.isReading,
                      view.isMarkdownDocument,
                      !view.compositionActive else { return }

                if isTableCell {
                    guard view.tableEditor.isActive,
                          !view.tableEditor.isComposing,
                          view.tableEditor.cellEditor.selectedRange() == snapshotSelection,
                          (view.tableEditor.cellEditor.string as NSString).length == snapshotLength else { return }
                } else {
                    guard !view.tableEditor.isActive,
                          document.revision == snapshotRevision,
                          view.selectedRange() == snapshotSelection else { return }
                }

                let lockedNow = document.readOnlyReason != nil
                    || document.issue == .recovery
                    || document.knowledgeRenameLocked
                    || (self.input?.knowledgeLocked == true)
                    || !view.isEditable

                document.formatToolbarState.update(
                    context: computed,
                    isComposing: false,
                    isEditingTableCell: isTableCell,
                    isReadOnlyOrLocked: lockedNow
                )
            }
        }
        private func installScrollObserver(for view: DiagramTextView) {
            guard let scroll = view.enclosingScrollView else { return }
            let clip = scroll.contentView
            if scrollObserver == nil {
                clip.postsBoundsChangedNotifications = true
                scrollObserver = NotificationCenter.default.addObserver(
                    forName: NSView.boundsDidChangeNotification, object: clip, queue: .main
                ) { [weak self] _ in
                    MainActor.assumeIsolated { self?.handleScrollBoundsChanged() }
                }
            }
            if liveScrollObserver == nil {
                liveScrollObserver = NotificationCenter.default.addObserver(
                    forName: NSScrollView.willStartLiveScrollNotification, object: scroll, queue: .main
                ) { [weak self] _ in
                    MainActor.assumeIsolated {
                        self?.userLiveScrolling = true
                        self?.userDidInteract()
                    }
                }
            }
            if endLiveScrollObserver == nil {
                endLiveScrollObserver = NotificationCenter.default.addObserver(
                    forName: NSScrollView.didEndLiveScrollNotification, object: scroll, queue: .main
                ) { [weak self] _ in
                    MainActor.assumeIsolated { self?.userLiveScrolling = false }
                }
            }
        }
        private func handleScrollBoundsChanged() {
            if pendingInitialAnchor != nil, !applyingInitialAnchor, !isSuppressingLayoutScroll,
               let clip = view?.enclosingScrollView?.contentView {
                if let lastY = lastAnchorScrollY, abs(clip.bounds.origin.y - lastY) > 1.0 {
                    cancelPendingInitialAnchor()
                } else if !appliedInitialAnchorOnce, clip.bounds.height > 1 {
                    applyPendingInitialAnchorIfReady()
                }
            }
            if let view, !view.isReading, view.tableEditor.isActive {
                view.tableEditor.repositionActionBar()
            }
            scheduleActiveHeadingSync()
        }
        private func scheduleActiveHeadingSync() {
            guard outlineScrollTask == nil else { return }
            outlineScrollTask = Task { @MainActor [weak self] in
                try? await Task.sleep(for: .milliseconds(60))
                guard let self, !Task.isCancelled else { return }
                self.outlineScrollTask = nil
                self.syncActiveHeading()
            }
        }
        func syncActiveHeading() {
            guard let view, let document else { return }
            let visible = view.effectiveVisibleRect
            let x = view.textContainerInset.width + 1
            let y = max(visible.minY + 18, view.textContainerInset.height + 1)
            let position = view.characterIndexForInsertion(at: CGPoint(x: x, y: y))
            if position != NSNotFound, position >= 0, position <= view.sourceUTF16Length {
                document.updateActiveHeading(for: position)
            }
        }
        func mediaSelectionChanged() { selectionChanged() }

        func alignTable() {
            guard let view, let document, view.isEditable, !view.compositionActive,
                  view.isMarkdownDocument else { return }
            let selection = view.selectedRange(), revision = document.revision
            let documentID = ObjectIdentifier(document)
            Task { [weak self, weak view, weak document] in
                guard let document,
                      let patch = try? await document.io.perform({ try $0.alignTable(caret: UInt64(selection.location)) }),
                      let self, let view,
                      self.document === document,
                      self.view === view,
                      document.viewOwner === self,
                      view.representedDocument == documentID,
                      view.window != nil,
                      !self.loading,
                      view.isEditable,
                      document.revision == revision,
                      view.selectedRange() == selection,
                      !view.compositionActive else { return }
                let storageLength = view.textStorage?.length ?? 0
                let range = NSRange(location: Int(patch.start), length: Int(patch.length))
                guard range.location >= 0, range.length >= 0,
                      NSMaxRange(range) <= min(view.sourceUTF16Length, storageLength) else { return }
                view.breakUndoCoalescing()
                view.insertText(patch.replacement, replacementRange: range)
                view.breakUndoCoalescing()
                view.undoManager?.setActionName(L10n.string("Align Table Source"))
                view.setSelectedRange(NSRange(location: min(selection.location, view.sourceUTF16Length), length: 0))
                self.selectionChanged()
            }
        }
        private func locateSource(_ ordinal: UInt32, range: NSRange) {
            guard let view, !view.compositionActive, let block = view.blocks.first(where: { $0.ordinal == ordinal }),
                  block.revision == document?.revision ?? 0, range.location >= block.range.location,
                  NSMaxRange(range) <= NSMaxRange(block.range) else { return }
            view.window?.makeFirstResponder(view)
            view.setSelectedRange(range)
            selectionChanged()
            view.scrollRangeToVisible(range)
        }
        private func editSource(_ ordinal: UInt32) {
            guard let view, !view.compositionActive, let block = view.blocks.first(where: { $0.ordinal == ordinal }) else { return }
            view.window?.makeFirstResponder(view)
            // 跳入源码由明确的“编辑源码”动作触发；节点行仍只处理折叠。
            let line = view.textStorage?.mutableString.lineRange(for: NSRange(location: block.range.location, length: 0))
            let start = view.isMermaidDocument ? block.range.location : line.map(NSMaxRange) ?? block.range.location
            view.setSelectedRange(NSRange(location: min(NSMaxRange(block.range) - 1, start), length: 0))
            selectionChanged()
            view.scrollRangeToVisible(view.selectedRange())
        }
        func schedule(force: Bool = false, debounce: Bool = false) {
            guard let input, let view, !loading else { return }
            guard !view.compositionActive else {
                view.diagramPending = false
                return
            }
            if view.sourceMode || view.isPlainTextDocument {
                pendingEditMayTouchRichSyntax = false
                generation += 1
                task?.cancel()
                task = nil
                view.diagramPending = false
                if view.isPlainTextDocument {
                    if !blocks.isEmpty || !preparedMath.isEmpty {
                        blocks = []
                        preparedMath = []
                        view.clearAttachedContent()
                        view.install([])
                        syncPreparedDiagrams()
                    }
                    if awaitingInitialMedia {
                        awaitingInitialMedia = false
                        applyPendingInitialAnchorIfReady()
                    }
                }
                return
            }
            let width = view.layoutContentWidth
            guard view.hasSettledContentWidth else { return }
            let dark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            let contrast = view.increasedContrast
            let fontSize = input.fontSize
            let bodyFont = input.bodyFont
            let codeFont = input.codeFont
            let scrollerStyle = view.formulaScrollerStyle
            guard force || abs(width - lastWidth) > 0.25 || dark != lastDark || contrast != lastIncreasedContrast
                || fontSize != lastFontSize || bodyFont != lastBodyFont || codeFont != lastCodeFont
                || scrollerStyle != lastScrollerStyle else { return }
            let themeOrContrastChanged = dark != lastDark || contrast != lastIncreasedContrast
            let isMmd = view.isMermaidDocument
            let hasExistingRichBlocks = !blocks.isEmpty || !view.blocks.isEmpty
                || !view.mediaBlocks.isEmpty || !preparedMath.isEmpty || !view.editingMathBlocks.isEmpty
            let touchedRichSyntax = pendingEditMayTouchRichSyntax
            if debounce, task == nil, !view.diagramPending,
               !isMmd, !themeOrContrastChanged, !hasExistingRichBlocks, !touchedRichSyntax,
               abs(width - lastWidth) <= 0.25, fontSize == lastFontSize,
               bodyFont == lastBodyFont, codeFont == lastCodeFont, scrollerStyle == lastScrollerStyle {
                generation += 1
                task?.cancel()
                task = nil
                view.diagramPending = false
                if pendingInitialAnchor != nil {
                    awaitingInitialMedia = false
                    applyPendingInitialAnchorIfReady()
                }
                return
            }
            pendingEditMayTouchRichSyntax = false
            let oldEditingMath = lastFontSize == fontSize ? preparedMath : []
            let oldTableMath = lastFontSize == fontSize ? view.mediaBlocks.flatMap { $0.prepared.math.flatMap { $0 } } : []
            #if DEBUG
            view.layoutRefreshCount += 1
            #if HORTUS_DEBUG_INSPECTION
            DiagramInspection.recordScrollStability(event: "editing_refresh", view: view,
                                                     details: ["content_width": width])
            #endif
            #endif
            lastWidth = width; lastDark = dark; lastIncreasedContrast = contrast
            lastFontSize = fontSize; lastBodyFont = bodyFont; lastCodeFont = codeFont; lastScrollerStyle = scrollerStyle
            generation += 1; let token = generation
            let scheduledInteraction = interactionGeneration
            task?.cancel(); view.diagramPending = true
            #if DEBUG
            view.layoutCancellationCount += 1
            #if HORTUS_DEBUG_INSPECTION
            DiagramInspection.recordScrollStability(event: "editing_cancel", view: view)
            #endif
            #endif
            let expected = document?.revision
            task = Task { [weak self] in
                guard let self else { return }
                do {
                    if debounce { try await Task.sleep(for: .milliseconds(150)) }
                    let source: String
                    var loaded: [NoteDiagram]
                    var media: [PreparedMedia] = []
                    var preparedEditingMath: [PreparedMathBlock] = []
                    if let document = input.document {
                        let (snapshot, wire, rawMath) = try await document.io.perform { session -> (DocumentSnapshot, [MediaBlock], [MathBlock]) in
                            let snapshot = try session.snapshot()
                            let wire = try session.mediaBlocks(width: width, size: fontSize)
                            let rawMath = (!isMmd && snapshot.text.contains("$")) ? try session.mathBlocks() : []
                            return (snapshot, wire, rawMath)
                        }
                        source = snapshot.text
                        media = await LocalImageCache.shared.prepare(
                            wire,
                            vault: input.vault,
                            size: fontSize,
                            mathService: input.mathService,
                            previousMath: oldTableMath
                        )
                        if !rawMath.isEmpty {
                            let editingBlocks = rawMath.map { block in
                                MathBlock(
                                    mask: block.mask,
                                    blockId: block.blockId,
                                    sourceStart: block.sourceStart,
                                    sourceLength: block.sourceLength,
                                    displayStart: block.sourceStart,
                                    displayLength: block.sourceLength,
                                    displaySource: block.displaySource,
                                    latex: block.latex,
                                    style: block.style,
                                    block: block.block
                                )
                            }
                            preparedEditingMath = await input.mathService.prepare(
                                editingBlocks,
                                source: source,
                                size: fontSize,
                                width: width,
                                displayText: source,
                                previous: oldEditingMath
                            )
                        }
                        loaded = try await input.service.blocks(snapshot: snapshot, vault: input.vault, note: input.path, core: input.core, documentIdentity: document.diagramIdentity)
                    } else {
                        source = input.text
                        loaded = try await input.service.blocks(source: source, mmd: isMmd,
                                                                 vault: input.vault, note: input.path, core: input.core)
                    }
                    for index in loaded.indices {
                        if let old = blocks.first(where: { $0.ordinal == loaded[index].ordinal }) { loaded[index].inherit(old) }
                    }
                    for index in loaded.indices {
                        if let diagram = view.diagramViews[loaded[index].ordinal] {
                            loaded[index].viewport = diagram.viewportAnchors()
                        }
                    }
                    let rendered = await input.service.render(source: source, mmd: isMmd,
                                                               blocks: loaded, width: width, dark: dark, requestGeneration: UInt64(token), fontGeneration: fontSize.bitPattern)
                    guard !Task.isCancelled, generation == token, !view.sourceMode, expected == document?.revision else { return }
                    guard !view.compositionActive else {
                        view.diagramPending = false
                        return
                    }
                    let mediaItems = media.map { NoteMedia(range: NSRange(location: Int($0.block.sourceStart), length: Int($0.block.sourceLength)), prepared: $0) }
                    let blockMathRanges = view.independentBlockMathParagraphRanges(for: preparedEditingMath)
                    let replacingRanges = rendered.map(\.range) + mediaItems.map(\.range) + blockMathRanges
                        + view.collapsedTypography.flatMap(\.hidden)
                    let blocksBefore = view.blocks
                    let mediaBefore = view.mediaBlocks
                    let mathBefore = view.editingMathBlocks
                    let mediaCountBefore = view.mediaViews.count
                    let mediaSizesBefore = view.mediaViews.map(\.preferredSize)
                    let projectionBefore = view.diagramStorage?.diagrams
                    let blockHeightsBefore = blocksBefore.map { $0.prepared?.scene.height ?? -1 }
                    let mathHeightsBefore = view.mathViews.map(\.preferredSize.height)
                    let diagramGeometryChangedBefore = rendered.count != blocksBefore.count
                        || view.expanded != view.installedExpandedSnapshot
                        || zip(blocksBefore, rendered).contains { old, new in
                            old.ordinal != new.ordinal
                                || old.range != new.range
                                || old.prepared?.scene.height != new.prepared?.scene.height
                                || old.reason != new.reason
                        }
                    let mediaGeometryChangedBefore = mediaItems.count != mediaBefore.count
                        || zip(mediaBefore, mediaItems).contains { old, new in
                            old.range != new.range
                                || old.prepared.reason != new.prepared.reason
                                || old.prepared.block.columns != new.prepared.block.columns
                                || abs(old.prepared.imageSize.width - new.prepared.imageSize.width) > 0.5
                                || abs(old.prepared.imageSize.height - new.prepared.imageSize.height) > 0.5
                                || old.prepared.math.count != new.prepared.math.count
                        }
                    let mathGeometryChangedBefore: Bool = {
                        guard preparedEditingMath.count == mathBefore.count else { return true }
                        for (old, new) in zip(mathBefore, preparedEditingMath) {
                            let newRange = NSRange(location: Int(new.block.sourceStart), length: Int(new.block.sourceLength))
                            let oldHeight = Double(old.item.prepared.math?.size.height ?? 0)
                            let oldEffective = old.item.prepared.math != nil ? oldHeight : old.item.prepared.fallbackHeight
                            let newHeight = Double(new.math?.size.height ?? 0)
                            let newEffective = new.math != nil ? newHeight : new.fallbackHeight
                            if old.item.prepared.block.blockId != new.block.blockId
                                || old.item.range != newRange
                                || abs(oldEffective - newEffective) > 0.5
                                || old.item.prepared.reason != new.reason {
                                return true
                            }
                        }
                        return false
                    }()
                    let predictedGeometryChanged = diagramGeometryChangedBefore || mediaGeometryChangedBefore || mathGeometryChangedBefore
                    let canCompensateViewport = pendingInitialAnchor == nil
                        && !userLiveScrolling
                        && interactionGeneration == scheduledInteraction
                    let visibleAnchor = (predictedGeometryChanged && canCompensateViewport)
                        ? captureVisibleAnchor(in: view, excluding: replacingRanges)
                        : nil
                    let editingTableActive = !view.isReading && view.tableEditor.isActive
                    blocks = rendered
                    preparedMath = preparedEditingMath
                    do {
                        beginLayoutScrollSuppression()
                        defer { endLayoutScrollSuppression() }
                        suppressSelection = true
                        view.install(rendered)
                        view.installEditingMath(preparedEditingMath, width: width, size: fontSize)
                        suppressSelection = false
                        if themeOrContrastChanged {
                            view.redrawInlineMath()
                            view.redrawMathViews()
                        }
                        syncPreparedDiagrams()
                        view.applySourceHighlight(caret: view.selectedRange().location)
                        view.installMedia(mediaItems,
                            width: width, size: fontSize, vault: input.vault,
                            bodyFont: input.bodyFont, codeFont: input.codeFont,
                            refresh: { [weak self] in self?.schedule(force: true) })
                        installEditingEmbeds(in: view)
                        // 初次打开保持图投影；用户后续移动选择才展开。
                        if debounce { selectionChanged() }
                        let mediaSizesUnchanged = view.mediaViews.count == mediaCountBefore
                            && zip(mediaSizesBefore, view.mediaViews.map(\.preferredSize)).allSatisfy { old, new in
                                abs(old.width - new.width) <= 0.5 && abs(old.height - new.height) <= 0.5
                            }
                        let actualGeometryUnchanged = !diagramGeometryChangedBefore
                            && !mediaGeometryChangedBefore
                            && !mathGeometryChangedBefore
                            && mediaSizesUnchanged
                            && view.diagramStorage?.diagrams == projectionBefore
                            && view.blocks.map({ $0.prepared?.scene.height ?? -1 }) == blockHeightsBefore
                            && view.mathViews.map(\.preferredSize.height) == mathHeightsBefore
                        let skipAnchorAndLayout = actualGeometryUnchanged
                            || (editingTableActive && view.tableEditor.isActive && mediaSizesUnchanged
                                && view.diagramStorage?.diagrams == projectionBefore
                                && view.blocks.map({ $0.prepared?.scene.height ?? -1 }) == blockHeightsBefore
                                && view.mathViews.map(\.preferredSize.height) == mathHeightsBefore)
                        if !skipAnchorAndLayout {
                            view.layoutSubtreeIfNeeded()
                        }
                        if pendingInitialAnchor != nil {
                            awaitingInitialMedia = false
                            applyPendingInitialAnchorIfReady()
                        } else if !skipAnchorAndLayout,
                                  let visibleAnchor,
                                  !userLiveScrolling,
                                  interactionGeneration == scheduledInteraction,
                                  !view.lastInstallRestoredDiagramViewport {
                            restoreVisibleAnchor(visibleAnchor, in: view)
                        }
                    }
                    view.diagramPending = false
                    #if DEBUG
                    view.layoutRenderCount += 1
                    #if HORTUS_DEBUG_INSPECTION
                    DiagramInspection.recordScrollStability(event: "editing_render", view: view)
                    (NSApp.delegate as? AppDelegate)?.inspectWhenReady()
                    #endif
                    #endif
                } catch {
                    guard !Task.isCancelled, token == generation else { return }
                    if pendingInitialAnchor != nil {
                        awaitingInitialMedia = false
                        applyPendingInitialAnchorIfReady()
                    }
                    view.diagramIssue = String(describing: error); view.diagramPending = false
                }
            }
        }
        private func toggle(ordinal: UInt32, id: String) {
            guard !view!.compositionActive, let index = blocks.firstIndex(where: { $0.ordinal == ordinal }) else { return }
            if blocks[index].collapsed.contains(id) { blocks[index].collapsed.remove(id) }
            else { blocks[index].collapsed.insert(id) }
            input?.remember(ordinal, blocks[index].collapsed.sorted())
            schedule(force: true)
        }
        func textLayoutManager(_ manager: NSTextLayoutManager, textLayoutFragmentFor location: any NSTextLocation,
                               in element: NSTextElement) -> NSTextLayoutFragment {
            let fragment = NoteLayoutFragment(textElement: element, range: nil)
            if let content = manager.textContentManager {
                view?.configure(fragment, at: content.offset(from: content.documentRange.location, to: location))
            }
            return fragment
        }
    }
}

/// 每个段落始终使用同一种片段；切换显示或改变宽度时只更新几何，不重建源码段落。
final class NoteLayoutFragment: NSTextLayoutFragment {
    var extraLineHeight: CGFloat = 22
    private var extraLine: SourceEmptyLine?
    override var textLineFragments: [NSTextLineFragment] {
        let lines = super.textLineFragments
        guard let last = lines.last, last.characterRange.length == 0 else { return lines }
        // AppKit 首次把光标移到文末时，会把同高空行的上方行距移进其高度。
        // 统一这个合成行的度量，源码行和插入位置都不随选择改变。
        if extraLine?.source !== last || extraLine?.height != extraLineHeight {
            extraLine = SourceEmptyLine(source: last, height: extraLineHeight)
        }
        return Array(lines.dropLast()) + [extraLine!]
    }
    var replacement: CGSize?
    var replacementPrefix: NSAttributedString?
    var previewHeight: CGFloat = 0
    var reason: String?
    var noticeWidth = 0.0
    var sourceMask: UInt32 = 0
    var headingLevel: Int = 0
    var quoteTextIndent: CGFloat = 16
    var quoteHead = true
    var quoteTail = true
    var isDark = false
    var bodyFontSize: Double = 15
    var bodyFontFamily: String?
    var codeFontFamily: String?
    var calloutCardStyle = false
    var calloutKind: CalloutKind = .note
    var calloutShowsIcon = false
    var calloutTopGap: CGFloat = 0
    var calloutVerticalPadding: CGFloat = 0
    var hasInlinePills = false
    var hasVectorCheckbox = false
    var codeBlockHead = false
    var codeBlockTail = false
    var codeBlockCardStyle = false
    var flushCodeBlockCards = false
    var codeBlockLanguage: String?
    var codeBlockHeaderHeight: CGFloat = 0
    var codeBlockTopGap: CGFloat = 0
    var codeBlockIsDark = false
    var blockPadding: CGFloat = 0
    var propertiesLine: NSAttributedString?
    var propertiesSummary: FrontmatterSummary?
    var enhancedContrast = false
    static let quoteBarWidth: CGFloat = 3
    static let h1RuleHeight: CGFloat = 1

    /// H1 底部 1 pt 呼吸细线透明度（浅色 0.11、深色 0.14、增强对比度 0.32）。
    nonisolated static func h1RuleAlpha(dark: Bool, increasedContrast: Bool) -> CGFloat {
        if increasedContrast { return 0.32 }
        return dark ? 0.14 : 0.11
    }

    /// 代码块卡片在文本容器坐标系下的水平范围 `[minX, maxX]`（0 为正文列左沿，`noticeWidth` 为正文列右沿）。
    /// 绘制、`renderingSurfaceBounds`、复制按钮定位与阅读态顶栏双击热区统一复用同一几何。
    func codeBlockCardHorizontalBounds() -> (minX: CGFloat, maxX: CGFloat) {
        let styleMask = SourceStyleMask(rawValue: sourceMask)
        if styleMask.containsAny(.quoteOrCallout) {
            let left = max(Self.quoteBarWidth + 8, quoteTextIndent)
            let rightInset: CGFloat = (styleMask.contains(.callout) && calloutCardStyle) ? 10 : 0
            let right = max(left + 40, noticeWidth - rightInset)
            return (left, right)
        }
        if flushCodeBlockCards {
            return (0, max(40, noticeWidth))
        }
        if layoutFragmentFrame.minX > 0.5 {
            let left = max(-10, layoutFragmentFrame.minX - 10)
            let right = max(left + 40, noticeWidth + 10)
            return (left, right)
        }
        return (-10, noticeWidth + 10)
    }
    /// H1 底部 1 pt 细分割线在当前片段内的 Y 坐标（落在标题文字降部下方清晰呼吸留白内，不贴字）。
    var h1RuleLocalY: CGFloat {
        let lastLine = textLineFragments.last(where: { $0.characterRange.length > 0 }) ?? textLineFragments.last
        let textBottom = lastLine?.typographicBounds.maxY ?? layoutFragmentFrame.height
        let trailing = layoutFragmentFrame.height - textBottom
        if trailing >= 10 {
            return floor(textBottom + min(trailing * 0.52, 10))
        }
        return floor(textBottom + 7)
    }
    override var layoutFragmentFrame: CGRect {
        guard let replacement else {
            var frame = super.layoutFragmentFrame
            frame.size.height += previewHeight
            return frame
        }
        return CGRect(
            origin: super.layoutFragmentFrame.origin,
            size: replacement
        )
    }
    override var renderingSurfaceBounds: CGRect {
        if let replacement {
            return CGRect(x: 0, y: reason == nil ? 0 : -24, width: replacement.width, height: replacement.height + (reason == nil ? 0 : 24))
        }
        var rect = super.renderingSurfaceBounds
        if reason != nil { rect.size.width = max(rect.width, noticeWidth) }
        if hasInlinePills || hasVectorCheckbox {
            rect = rect.insetBy(dx: -4, dy: -2)
        }
        let styleMask = SourceStyleMask(rawValue: sourceMask)
        if styleMask.containsAny([.codeBlock, .quote, .callout]) {
            // 原生表面默认只覆盖字形；块底色、Callout 圆角卡片与位于正文列左沿的 3 pt 引用竖条也要纳入绘制范围。
            let leftExtend = flushCodeBlockCards ? min(0, -layoutFragmentFrame.minX) : min(-12, -layoutFragmentFrame.minX)
            let rightPad: CGFloat
            if styleMask.contains(.codeBlock) && codeBlockCardStyle {
                let cardBounds = codeBlockCardHorizontalBounds()
                rightPad = max(flushCodeBlockCards ? 2 : 12, cardBounds.maxX - noticeWidth + 2)
            } else {
                rightPad = flushCodeBlockCards ? 2 : 5
            }
            rect = rect.union(CGRect(x: leftExtend, y: -1, width: noticeWidth + rightPad - leftExtend, height: layoutFragmentFrame.height + 2))
        }
        if styleMask.contains(.rule) {
            // 非活动分隔线源码隐藏后字形宽度为零，水平细线仍须纳入完整绘制表面。
            rect = rect.union(CGRect(x: 0, y: 0, width: noticeWidth, height: layoutFragmentFrame.height))
        }
        if headingLevel == 1 {
            // H1 底部 1 pt 细分割线覆盖正文列宽，纳入绘制表面防止裁切。
            let ruleWidth = max(0, noticeWidth - layoutFragmentFrame.minX)
            rect = rect.union(CGRect(x: 0, y: 0, width: ruleWidth,
                                     height: max(layoutFragmentFrame.height, h1RuleLocalY + Self.h1RuleHeight)))
        }
        return rect
    }
    override var topMargin: CGFloat {
        super.topMargin
            + (reason == nil ? 0 : 24)
            + (calloutCardStyle && quoteHead ? calloutTopGap + calloutVerticalPadding : 0)
            + (codeBlockHead ? (codeBlockCardStyle ? codeBlockTopGap + codeBlockHeaderHeight + blockPadding : blockPadding) : 0)
    }

    override var bottomMargin: CGFloat {
        super.bottomMargin
            + (codeBlockTail ? blockPadding : 0)
            + (calloutCardStyle && quoteTail ? calloutVerticalPadding : 0)
    }

    /// 提取当前段落全部行内微胶囊（行内代码 / 正文标签 / 荧光高亮）的逐行包围盒，支持单行与跨折行。
    func inlinePillRects(at origin: CGPoint) -> [(kind: InlinePillMask, rect: CGRect)] {
        var result: [(InlinePillMask, CGRect)] = []
        let drawOrder: [InlinePillMask] = [.highlight, .tag, .inlineCode]
        for lineFragment in textLineFragments {
            let lineRange = lineFragment.characterRange
            guard lineRange.length > 0 else { continue }
            let attr = lineFragment.attributedString
            guard NSMaxRange(lineRange) <= attr.length else { continue }
            let rawNS = attr.string as NSString
            let baselineY = origin.y + lineFragment.typographicBounds.minY + lineFragment.glyphOrigin.y
            attr.enumerateAttribute(.inlinePill, in: lineRange, options: []) { value, runRange, _ in
                guard let raw = value as? Int, raw != 0 else { return }
                let pillMask = InlinePillMask(rawValue: raw)
                var trimEnd = NSMaxRange(runRange)
                while trimEnd > runRange.location {
                    let ch = rawNS.character(at: trimEnd - 1)
                    if ch == 0x0A || ch == 0x0D || ch == 0x2060 {
                        trimEnd -= 1
                    } else {
                        break
                    }
                }
                var trimStart = runRange.location
                while trimStart < trimEnd && rawNS.character(at: trimStart) == 0x2060 {
                    trimStart += 1
                }
                guard trimEnd > trimStart else { return }
                let startX = lineFragment.locationForCharacter(at: trimStart).x
                var endX = lineFragment.locationForCharacter(at: trimEnd).x
                if endX <= startX + 0.5 && trimEnd >= NSMaxRange(lineRange) {
                    endX = lineFragment.typographicBounds.width
                }
                guard endX > startX + 0.5 else { return }
                let font = (attr.attribute(.font, at: trimStart, effectiveRange: nil) as? NSFont)
                    ?? AppFonts.bodyFont(family: bodyFontFamily, size: bodyFontSize)
                let glyphTop = baselineY - font.ascender
                let glyphHeight = max(1, font.ascender - font.descender)
                for kind in drawOrder where pillMask.contains(kind) {
                    let style: InlinePillStyle
                    switch kind {
                    case .inlineCode:
                        style = InlinePillTheme.inlineCodeStyle(dark: isDark, increasedContrast: enhancedContrast)
                    case .tag:
                        style = InlinePillTheme.tagStyle(dark: isDark, increasedContrast: enhancedContrast)
                    default:
                        style = InlinePillTheme.highlightStyle(dark: isDark, increasedContrast: enhancedContrast)
                    }
                    let pillRect = CGRect(
                        x: origin.x + lineFragment.typographicBounds.minX + startX - style.horizontalPadding,
                        y: glyphTop - style.verticalPadding,
                        width: (endX - startX) + style.horizontalPadding * 2,
                        height: glyphHeight + style.verticalPadding * 2
                    )
                    result.append((kind, pillRect))
                }
            }
        }
        return result
    }

    /// 提取当前段落全部矢量圆角任务复选框的绘制盒与完成态。
    func vectorTaskCheckboxRects(at origin: CGPoint) -> [(checked: Bool, rect: CGRect)] {
        var result: [(Bool, CGRect)] = []
        for lineFragment in textLineFragments {
            let lineRange = lineFragment.characterRange
            guard lineRange.length > 0 else { continue }
            let attr = lineFragment.attributedString
            guard NSMaxRange(lineRange) <= attr.length else { continue }
            let baselineY = origin.y + lineFragment.typographicBounds.minY + lineFragment.glyphOrigin.y
            attr.enumerateAttribute(.vectorTaskCheckbox, in: lineRange, options: []) { value, runRange, _ in
                guard let isChecked = value as? Bool else { return }
                let startX = lineFragment.locationForCharacter(at: runRange.location).x
                let endIndex = min(NSMaxRange(runRange), NSMaxRange(lineRange))
                var endX = lineFragment.locationForCharacter(at: endIndex).x
                if endX <= startX + 0.5 && endIndex >= NSMaxRange(lineRange) {
                    endX = lineFragment.typographicBounds.width
                }
                let font = (attr.attribute(.font, at: runRange.location, effectiveRange: nil) as? NSFont)
                    ?? AppFonts.bodyFont(family: bodyFontFamily, size: bodyFontSize)
                let boxSize = TaskCheckboxTheme.boxSize(fontSize: Double(font.pointSize))
                let glyphWidth = max(0, endX - startX)
                let boxX = origin.x + lineFragment.typographicBounds.minX
                    + (glyphWidth > 0.5 ? (startX + endX - boxSize) * 0.5 : startX)
                let capCenterY = baselineY - font.capHeight * 0.5
                let boxY = round(capCenterY - boxSize * 0.5)
                result.append((isChecked, CGRect(x: boxX, y: boxY, width: boxSize, height: boxSize)))
            }
        }
        return result
    }

    override func draw(at point: CGPoint, in context: CGContext) {
        if let propertiesSummary {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
            drawPropertiesStrip(at: point, summary: propertiesSummary)
            NSGraphicsContext.restoreGraphicsState()
            return
        }
        if let propertiesLine {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
            propertiesLine.draw(with: CGRect(origin: point, size: CGSize(width: noticeWidth, height: layoutFragmentFrame.height)),
                                options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine])
            NSGraphicsContext.restoreGraphicsState()
            return
        }
        if replacement != nil {
            drawReason(at: point, in: context)
            return
        }
        let styleMask = SourceStyleMask(rawValue: sourceMask)
        if styleMask.containsAny([.codeBlock, .quote, .callout]) {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
            let columnLeft = point.x - layoutFragmentFrame.minX
            let inQuoteOrCallout = styleMask.containsAny(.quoteOrCallout)
            if inQuoteOrCallout {
                if styleMask.contains(.callout) && calloutCardStyle {
                    drawCalloutCard(at: point, columnLeft: columnLeft)
                } else {
                    let barX = columnLeft
                    NSColor.secondaryLabelColor.withAlphaComponent(enhancedContrast ? 0.65 : 0.32).setFill()
                    let firstLine = textLineFragments.first(where: { $0.characterRange.length > 0 }) ?? textLineFragments.first
                    let lastLine = textLineFragments.last(where: { $0.characterRange.length > 0 }) ?? textLineFragments.last
                    let isCodeCard = styleMask.contains(.codeBlock) && codeBlockCardStyle
                    let topInset: CGFloat
                    if quoteHead {
                        topInset = (isCodeCard && codeBlockHead)
                            ? codeBlockTopGap + 2
                            : max(2, (firstLine?.typographicBounds.minY ?? 2) - 2)
                    } else {
                        topInset = 0
                    }
                    let bottomY: CGFloat
                    if quoteTail {
                        bottomY = (isCodeCard && codeBlockTail)
                            ? max(topInset, layoutFragmentFrame.height - 2)
                            : min(layoutFragmentFrame.height - 2, (lastLine?.typographicBounds.maxY ?? layoutFragmentFrame.height) + 2)
                    } else {
                        bottomY = layoutFragmentFrame.height
                    }
                    // TextKit 2 会把段落左缩进计入 layoutFragmentFrame.minX（point.x 已包含缩进）；
                    // 扣除 layoutFragmentFrame.minX 让 3 pt 引用竖条稳稳对齐正文列左沿，与缩进文字/内嵌代码卡片留出清晰间距。
                    CGRect(x: barX, y: point.y + topInset, width: Self.quoteBarWidth,
                           height: max(0, bottomY - topInset)).fill()
                }
            }
            if styleMask.contains(.codeBlock) {
                if codeBlockCardStyle {
                    drawCodeBlockCard(at: point)
                } else {
                    let rect: CGRect
                    if inQuoteOrCallout {
                        let left = max(Self.quoteBarWidth + 8, quoteTextIndent) - 4
                        let right = max(left + 20, noticeWidth - (calloutCardStyle ? 10 : 0))
                        rect = CGRect(x: columnLeft + left, y: point.y, width: right - left, height: layoutFragmentFrame.height)
                    } else if flushCodeBlockCards {
                        rect = CGRect(x: columnLeft, y: point.y, width: noticeWidth, height: layoutFragmentFrame.height)
                    } else {
                        rect = CGRect(x: point.x - 5, y: point.y, width: noticeWidth + 10, height: layoutFragmentFrame.height)
                    }
                    NSColor.labelColor.withAlphaComponent(enhancedContrast ? 0.10 : 0.045).setFill()
                    rect.fill()
                }
            }
            NSGraphicsContext.restoreGraphicsState()
        }
        if styleMask.contains(.rule) {
            context.saveGState()
            context.setFillColor(NSColor.separatorColor.cgColor)
            let ruleY = point.y + floor((layoutFragmentFrame.height - 0.5) / 2)
            context.fill(CGRect(x: point.x, y: ruleY, width: noticeWidth, height: 0.5))
            context.restoreGState()
        }
        if hasInlinePills {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
            drawInlinePills(at: point)
            NSGraphicsContext.restoreGraphicsState()
        }
        super.draw(at: point, in: context)
        if hasVectorCheckbox {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
            drawVectorTaskCheckboxes(at: point, in: context)
            NSGraphicsContext.restoreGraphicsState()
        }
        if headingLevel == 1 {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
            NSColor.separatorColor.withAlphaComponent(Self.h1RuleAlpha(dark: isDark, increasedContrast: enhancedContrast)).setFill()
            let ruleWidth = max(0, noticeWidth - layoutFragmentFrame.minX)
            CGRect(x: point.x, y: point.y + h1RuleLocalY,
                   width: ruleWidth, height: Self.h1RuleHeight).fill()
            NSGraphicsContext.restoreGraphicsState()
        }
        drawReason(at: point, in: context)
    }

    private func drawCalloutCard(at point: CGPoint, columnLeft: CGFloat) {
        let topGap = quoteHead ? calloutTopGap : 0
        let topOuterInset: CGFloat = quoteHead ? 1.5 : 0
        let bottomOuterInset: CGFloat = quoteTail ? 1.5 : 0
        let cardRect = CGRect(
            x: columnLeft,
            y: point.y + topGap + topOuterInset,
            width: max(0, noticeWidth),
            height: max(0, layoutFragmentFrame.height - topGap - topOuterInset - bottomOuterInset)
        )
        guard cardRect.width > 2, cardRect.height > 1 else { return }

        let r = min(CalloutTheme.cornerRadius, cardRect.width / 2, cardRect.height / 2)
        let topR: CGFloat = quoteHead ? r : 0
        let botR: CGFloat = quoteTail ? r : 0
        let palette = CalloutTheme.palette(for: calloutKind, dark: isDark, increasedContrast: enhancedContrast)

        let fillPath = Self.cardPath(rect: cardRect, topRadius: topR, bottomRadius: botR)
        palette.background.setFill()
        fillPath.fill()

        // 左侧 3 pt 语义竖条裁剪在 10 pt 连续圆角路径内部，顶部与底部圆角过渡柔和顺滑。
        NSGraphicsContext.saveGraphicsState()
        fillPath.addClip()
        palette.accentBar.setFill()
        CGRect(x: cardRect.minX, y: cardRect.minY, width: CalloutTheme.accentBarWidth, height: cardRect.height).fill()
        NSGraphicsContext.restoreGraphicsState()

        let strokeW = enhancedContrast ? CalloutTheme.increasedContrastBorderWidth : CalloutTheme.borderWidth
        let halfStroke = strokeW * 0.5
        let strokeRect = CGRect(
            x: cardRect.minX + halfStroke,
            y: cardRect.minY + (quoteHead ? halfStroke : 0),
            width: max(0, cardRect.width - strokeW),
            height: max(0, cardRect.height - (quoteHead ? halfStroke : 0) - (quoteTail ? halfStroke : 0))
        )
        palette.border.setStroke()
        if quoteHead && quoteTail {
            let strokePath = Self.cardPath(
                rect: strokeRect,
                topRadius: max(0, topR - halfStroke),
                bottomRadius: max(0, botR - halfStroke)
            )
            strokePath.lineWidth = strokeW
            strokePath.stroke()
        } else {
            let edge = NSBezierPath()
            edge.lineWidth = strokeW
            if quoteHead {
                let cr = max(0, topR - halfStroke)
                edge.move(to: CGPoint(x: strokeRect.minX, y: strokeRect.maxY))
                edge.line(to: CGPoint(x: strokeRect.minX, y: strokeRect.minY + cr))
                edge.appendArc(from: CGPoint(x: strokeRect.minX, y: strokeRect.minY),
                               to: CGPoint(x: strokeRect.minX + cr, y: strokeRect.minY), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX - cr, y: strokeRect.minY))
                edge.appendArc(from: CGPoint(x: strokeRect.maxX, y: strokeRect.minY),
                               to: CGPoint(x: strokeRect.maxX, y: strokeRect.minY + cr), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY))
            } else if quoteTail {
                let cr = max(0, botR - halfStroke)
                edge.move(to: CGPoint(x: strokeRect.minX, y: strokeRect.minY))
                edge.line(to: CGPoint(x: strokeRect.minX, y: strokeRect.maxY - cr))
                edge.appendArc(from: CGPoint(x: strokeRect.minX, y: strokeRect.maxY),
                               to: CGPoint(x: strokeRect.minX + cr, y: strokeRect.maxY), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX - cr, y: strokeRect.maxY))
                edge.appendArc(from: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY),
                               to: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY - cr), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX, y: strokeRect.minY))
            } else {
                edge.move(to: CGPoint(x: strokeRect.minX, y: strokeRect.minY))
                edge.line(to: CGPoint(x: strokeRect.minX, y: strokeRect.maxY))
                edge.move(to: CGPoint(x: strokeRect.maxX, y: strokeRect.minY))
                edge.line(to: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY))
            }
            edge.stroke()
        }

        if calloutShowsIcon,
           let firstLine = textLineFragments.first(where: { $0.characterRange.length > 0 }) ?? textLineFragments.first {
            let iconSide = CalloutTheme.iconSize(fontSize: bodyFontSize)
            let weight: NSFont.Weight = enhancedContrast ? .semibold : .medium
            let config = NSImage.SymbolConfiguration(pointSize: iconSide * 0.92, weight: weight)
                .applying(NSImage.SymbolConfiguration(paletteColors: [palette.title]))
            if let symbol = NSImage(systemSymbolName: calloutKind.symbolName, accessibilityDescription: nil)?
                .withSymbolConfiguration(config) {
                let titleFont = AppFonts.bodyFont(family: bodyFontFamily, size: bodyFontSize, weight: .semibold)
                let baselineY = point.y + firstLine.typographicBounds.minY + firstLine.glyphOrigin.y
                let capCenterY = baselineY - titleFont.capHeight * 0.5
                let box = CGRect(
                    x: columnLeft + quoteTextIndent,
                    y: round(capCenterY - iconSide * 0.5),
                    width: iconSide,
                    height: iconSide
                )
                let symSize = symbol.size
                let targetRect: CGRect
                if symSize.width > 0.5 && symSize.height > 0.5 {
                    let scale = min(box.width / symSize.width, box.height / symSize.height)
                    let drawW = symSize.width * scale
                    let drawH = symSize.height * scale
                    targetRect = CGRect(
                        x: box.minX + (box.width - drawW) * 0.5,
                        y: box.minY + (box.height - drawH) * 0.5,
                        width: drawW,
                        height: drawH
                    )
                } else {
                    targetRect = box
                }
                symbol.draw(in: targetRect, from: .zero, operation: .sourceOver, fraction: 1.0, respectFlipped: true, hints: nil)
            }
        }
    }

    private func drawInlinePills(at point: CGPoint) {
        let pills = inlinePillRects(at: point)
        for item in pills {
            let style: InlinePillStyle
            switch item.kind {
            case .inlineCode:
                style = InlinePillTheme.inlineCodeStyle(dark: isDark, increasedContrast: enhancedContrast)
            case .tag:
                style = InlinePillTheme.tagStyle(dark: isDark, increasedContrast: enhancedContrast)
            default:
                style = InlinePillTheme.highlightStyle(dark: isDark, increasedContrast: enhancedContrast)
            }
            let r = min(style.cornerRadius, item.rect.width * 0.5, item.rect.height * 0.5)
            let path = NSBezierPath(roundedRect: item.rect, xRadius: r, yRadius: r)
            style.fill.setFill()
            path.fill()
            if let border = style.border {
                let strokeRect = item.rect.insetBy(dx: style.borderWidth * 0.5, dy: style.borderWidth * 0.5)
                let strokeR = max(0, r - style.borderWidth * 0.5)
                let strokePath = NSBezierPath(roundedRect: strokeRect, xRadius: strokeR, yRadius: strokeR)
                border.setStroke()
                strokePath.lineWidth = style.borderWidth
                strokePath.stroke()
            }
        }
    }

    private func drawVectorTaskCheckboxes(at point: CGPoint, in context: CGContext) {
        let boxes = vectorTaskCheckboxRects(at: point)
        for item in boxes {
            let rect = item.rect
            let r = min(TaskCheckboxTheme.cornerRadius, rect.width * 0.5, rect.height * 0.5)
            if item.checked {
                let fillPath = NSBezierPath(roundedRect: rect, xRadius: r, yRadius: r)
                TaskCheckboxTheme.checkedFill(dark: isDark, increasedContrast: enhancedContrast).setFill()
                fillPath.fill()

                context.saveGState()
                context.setStrokeColor(TaskCheckboxTheme.checkedCheckmark(dark: isDark, increasedContrast: enhancedContrast).cgColor)
                context.setLineWidth(max(1.55, rect.width * 0.145))
                context.setLineCap(.round)
                context.setLineJoin(.round)
                context.beginPath()
                context.move(to: CGPoint(x: rect.minX + rect.width * 0.26, y: rect.minY + rect.height * 0.52))
                context.addLine(to: CGPoint(x: rect.minX + rect.width * 0.44, y: rect.minY + rect.height * 0.70))
                context.addLine(to: CGPoint(x: rect.minX + rect.width * 0.76, y: rect.minY + rect.height * 0.34))
                context.strokePath()
                context.restoreGState()
            } else {
                let strokeW: CGFloat = enhancedContrast ? 1.5 : 1.25
                let insetRect = rect.insetBy(dx: strokeW * 0.5, dy: strokeW * 0.5)
                let path = NSBezierPath(roundedRect: insetRect, xRadius: max(0, r - strokeW * 0.5), yRadius: max(0, r - strokeW * 0.5))
                TaskCheckboxTheme.uncheckedFill(dark: isDark, increasedContrast: enhancedContrast).setFill()
                path.fill()
                TaskCheckboxTheme.uncheckedBorder(dark: isDark, increasedContrast: enhancedContrast).setStroke()
                path.lineWidth = strokeW
                path.stroke()
            }
        }
    }

    private func drawPropertiesStrip(at point: CGPoint, summary: FrontmatterSummary) {
        let stripRect = CGRect(origin: point, size: CGSize(width: noticeWidth, height: layoutFragmentFrame.height))
        guard stripRect.width > 12, stripRect.height > 4 else { return }

        let propSize = max(11, floor(bodyFontSize * 0.85 * 2) / 2)
        let labelFont = AppFonts.bodyFont(family: bodyFontFamily, size: max(10.5, propSize - 0.5), weight: .medium)
        let keyFont = AppFonts.bodyFont(family: bodyFontFamily, size: propSize, weight: .regular)
        let valueFont = AppFonts.bodyFont(family: bodyFontFamily, size: propSize, weight: .regular)
        let pillFont = AppFonts.bodyFont(family: bodyFontFamily, size: max(10.5, propSize - 0.5), weight: .medium)

        let labelColor = enhancedContrast ? NSColor.secondaryLabelColor : NSColor.tertiaryLabelColor
        let keyColor = enhancedContrast
            ? NSColor.secondaryLabelColor
            : NSColor.secondaryLabelColor.withAlphaComponent(0.76)
        let valueColor = enhancedContrast
            ? NSColor.labelColor
            : NSColor.labelColor.withAlphaComponent(0.84)
        let dividerColor = NSColor.separatorColor.withAlphaComponent(enhancedContrast ? 0.55 : 0.30)

        let centerY = stripRect.minY + stripRect.height * 0.5
        let maxX = stripRect.maxX
        var x = stripRect.minX

        func drawInlineText(_ string: String, font: NSFont, color: NSColor, maxWidth: CGFloat) -> CGFloat {
            guard maxWidth > 4, !string.isEmpty else { return 0 }
            let paragraph = NSMutableParagraphStyle()
            paragraph.lineBreakMode = .byTruncatingTail
            let attrs: [NSAttributedString.Key: Any] = [
                .font: font,
                .foregroundColor: color,
                .paragraphStyle: paragraph,
            ]
            let measured = ceil((string as NSString).size(withAttributes: attrs).width)
            let drawW = min(measured, maxWidth)
            let textH = ceil(font.ascender - font.descender + font.leading)
            let textY = floor(centerY - textH * 0.5)
            (string as NSString).draw(
                with: CGRect(x: x, y: textY, width: drawW, height: textH),
                options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
                attributes: attrs
            )
            return drawW
        }

        // 1. 左侧低调 `属性` / `Properties` 微标 + 细竖分隔
        let labelW = drawInlineText(summary.label, font: labelFont, color: labelColor, maxWidth: maxX - x)
        x += labelW
        guard !summary.fields.isEmpty, x + 16 < maxX else { return }

        x += 8
        dividerColor.setFill()
        let divH = min(stripRect.height - 6, max(10, propSize))
        CGRect(x: floor(x), y: floor(centerY - divH * 0.5), width: 0.5, height: divH).fill()
        x += 9

        // 2. 逐项绘制结构化键值与无方括号微胶囊，超宽时右侧自然截断不溢出
        let ellipsis = "…"
        let ellipsisAttrs: [NSAttributedString.Key: Any] = [.font: valueFont, .foregroundColor: labelColor]
        let ellipsisW = ceil((ellipsis as NSString).size(withAttributes: ellipsisAttrs).width)

        for (fieldIdx, field) in summary.fields.enumerated() {
            if fieldIdx > 0 {
                if x + 18 >= maxX {
                    _ = drawInlineText(ellipsis, font: valueFont, color: labelColor, maxWidth: maxX - x)
                    break
                }
                x += 5
                let dotW = drawInlineText("·", font: keyFont, color: labelColor, maxWidth: maxX - x)
                x += dotW + 5
            }

            switch field {
            case .scalar(let key, let value):
                let keyText = key + ":"
                let keyW = ceil((keyText as NSString).size(withAttributes: [.font: keyFont]).width)
                if x + keyW + 8 > maxX {
                    _ = drawInlineText(ellipsis, font: valueFont, color: labelColor, maxWidth: maxX - x)
                    return
                }
                x += drawInlineText(keyText, font: keyFont, color: keyColor, maxWidth: maxX - x)
                if !value.isEmpty {
                    x += 4
                    let remaining = maxX - x
                    let valMeasured = ceil((value as NSString).size(withAttributes: [.font: valueFont]).width)
                    let drawn = drawInlineText(value, font: valueFont, color: valueColor, maxWidth: remaining)
                    x += drawn
                    if valMeasured > remaining {
                        return
                    }
                }
            case .pills(let key, let items, let isTag):
                let keyText = key + ":"
                let keyW = ceil((keyText as NSString).size(withAttributes: [.font: keyFont]).width)
                if x + keyW + 12 > maxX {
                    _ = drawInlineText(ellipsis, font: valueFont, color: labelColor, maxWidth: maxX - x)
                    return
                }
                x += drawInlineText(keyText, font: keyFont, color: keyColor, maxWidth: maxX - x) + 6
                let pillStyle = isTag
                    ? InlinePillTheme.tagStyle(dark: isDark, increasedContrast: enhancedContrast)
                    : InlinePillTheme.inlineCodeStyle(dark: isDark, increasedContrast: enhancedContrast)
                let pillTextColor = isTag
                    ? InlinePillTheme.tagTextColor(dark: isDark, increasedContrast: enhancedContrast)
                    : valueColor
                let pillTextH = ceil(pillFont.ascender - pillFont.descender)
                let pillH = min(stripRect.height - 2, pillTextH + 4)
                let pillY = floor(centerY - pillH * 0.5)
                let hPad: CGFloat = 6.0

                for (itemIdx, item) in items.enumerated() {
                    if itemIdx > 0 { x += 5 }
                    let itemW = ceil((item as NSString).size(withAttributes: [.font: pillFont]).width)
                    let pillW = itemW + hPad * 2
                    let reserveForMore = (itemIdx + 1 < items.count || fieldIdx + 1 < summary.fields.count) ? ellipsisW + 4 : 0
                    if x + pillW > maxX - reserveForMore {
                        if maxX - x >= ellipsisW {
                            _ = drawInlineText(ellipsis, font: valueFont, color: labelColor, maxWidth: maxX - x)
                        }
                        return
                    }
                    let pillRect = CGRect(x: x, y: pillY, width: pillW, height: pillH)
                    let r = min(5.0, pillRect.height * 0.5, pillRect.width * 0.5)
                    let path = NSBezierPath(roundedRect: pillRect, xRadius: r, yRadius: r)
                    pillStyle.fill.setFill()
                    path.fill()
                    if let border = pillStyle.border {
                        let sw = pillStyle.borderWidth
                        let sp = NSBezierPath(roundedRect: pillRect.insetBy(dx: sw * 0.5, dy: sw * 0.5),
                                              xRadius: max(0, r - sw * 0.5), yRadius: max(0, r - sw * 0.5))
                        border.setStroke()
                        sp.lineWidth = sw
                        sp.stroke()
                    }
                    let textY = floor(pillRect.midY - pillTextH * 0.5)
                    (item as NSString).draw(
                        in: CGRect(x: pillRect.minX + hPad, y: textY, width: itemW, height: pillTextH),
                        withAttributes: [.font: pillFont, .foregroundColor: pillTextColor]
                    )
                    x += pillW
                }
            case .plain(let text):
                let remaining = maxX - x
                let measured = ceil((text as NSString).size(withAttributes: [.font: valueFont]).width)
                let drawn = drawInlineText(text, font: valueFont, color: keyColor, maxWidth: remaining)
                x += drawn
                if measured > remaining {
                    return
                }
            }
        }
    }
    private func drawCodeBlockCard(at point: CGPoint) {
        let topGap = codeBlockHead ? codeBlockTopGap : 0
        let bottomInset = (calloutCardStyle && quoteTail) ? calloutVerticalPadding : 0
        let cardBounds = codeBlockCardHorizontalBounds()
        let columnLeft = point.x - layoutFragmentFrame.minX
        let cardRect = CGRect(
            x: columnLeft + cardBounds.minX,
            y: point.y + topGap,
            width: max(0, cardBounds.maxX - cardBounds.minX),
            height: max(0, layoutFragmentFrame.height - topGap - bottomInset)
        )
        let r: CGFloat = min(8, cardRect.width / 2, cardRect.height / 2)
        let topR: CGFloat = codeBlockHead ? r : 0
        let botR: CGFloat = codeBlockTail ? r : 0

        let fillPath = Self.cardPath(rect: cardRect, topRadius: topR, bottomRadius: botR)
        CodeSyntaxPalette.cardBackgroundColor(dark: codeBlockIsDark, increasedContrast: enhancedContrast).setFill()
        fillPath.fill()

        let strokeRect = CGRect(
            x: cardRect.minX + 0.25,
            y: cardRect.minY + (codeBlockHead ? 0.25 : 0),
            width: max(0, cardRect.width - 0.5),
            height: max(0, cardRect.height - (codeBlockHead ? 0.25 : 0) - (codeBlockTail ? 0.25 : 0))
        )
        let borderColor = CodeSyntaxPalette.cardBorderColor(dark: codeBlockIsDark, increasedContrast: enhancedContrast)
        borderColor.setStroke()

        if codeBlockHead && codeBlockTail {
            let strokePath = Self.cardPath(rect: strokeRect, topRadius: max(0, topR - 0.25), bottomRadius: max(0, botR - 0.25))
            strokePath.lineWidth = 0.5
            strokePath.stroke()
        } else {
            let edge = NSBezierPath()
            edge.lineWidth = 0.5
            if codeBlockHead {
                let cr = max(0, topR - 0.25)
                edge.move(to: CGPoint(x: strokeRect.minX, y: strokeRect.maxY))
                edge.line(to: CGPoint(x: strokeRect.minX, y: strokeRect.minY + cr))
                edge.appendArc(from: CGPoint(x: strokeRect.minX, y: strokeRect.minY),
                               to: CGPoint(x: strokeRect.minX + cr, y: strokeRect.minY), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX - cr, y: strokeRect.minY))
                edge.appendArc(from: CGPoint(x: strokeRect.maxX, y: strokeRect.minY),
                               to: CGPoint(x: strokeRect.maxX, y: strokeRect.minY + cr), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY))
            } else if codeBlockTail {
                let cr = max(0, botR - 0.25)
                edge.move(to: CGPoint(x: strokeRect.minX, y: strokeRect.minY))
                edge.line(to: CGPoint(x: strokeRect.minX, y: strokeRect.maxY - cr))
                edge.appendArc(from: CGPoint(x: strokeRect.minX, y: strokeRect.maxY),
                               to: CGPoint(x: strokeRect.minX + cr, y: strokeRect.maxY), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX - cr, y: strokeRect.maxY))
                edge.appendArc(from: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY),
                               to: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY - cr), radius: cr)
                edge.line(to: CGPoint(x: strokeRect.maxX, y: strokeRect.minY))
            } else {
                edge.move(to: CGPoint(x: strokeRect.minX, y: strokeRect.minY))
                edge.line(to: CGPoint(x: strokeRect.minX, y: strokeRect.maxY))
                edge.move(to: CGPoint(x: strokeRect.maxX, y: strokeRect.minY))
                edge.line(to: CGPoint(x: strokeRect.maxX, y: strokeRect.maxY))
            }
            edge.stroke()
        }

        if codeBlockHead, codeBlockHeaderHeight > 0 {
            let sepY = floor(cardRect.minY + codeBlockHeaderHeight) + 0.25
            CodeSyntaxPalette.cardHeaderSeparatorColor(dark: codeBlockIsDark, increasedContrast: enhancedContrast).setStroke()
            let sep = NSBezierPath()
            sep.lineWidth = 0.5
            sep.move(to: CGPoint(x: cardRect.minX + 0.5, y: sepY))
            sep.line(to: CGPoint(x: cardRect.maxX - 0.5, y: sepY))
            sep.stroke()

            if let label = codeBlockLanguage, !label.isEmpty {
                let fontSize = max(10, floor(codeBlockHeaderHeight * 0.42))
                let font = AppFonts.codeFont(family: codeFontFamily, size: fontSize, weight: .medium)
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: font,
                    .foregroundColor: NSColor.secondaryLabelColor,
                ]
                let textHeight = ceil(font.ascender - font.descender + font.leading)
                let textY = cardRect.minY + floor((codeBlockHeaderHeight - textHeight) / 2)
                (label as NSString).draw(
                    in: CGRect(x: cardRect.minX + 12, y: textY, width: max(0, cardRect.width - 52), height: textHeight),
                    withAttributes: attrs
                )
            }
        }
    }

    private static func cardPath(rect: CGRect, topRadius: CGFloat, bottomRadius: CGFloat) -> NSBezierPath {
        if topRadius == 0 && bottomRadius == 0 {
            return NSBezierPath(rect: rect)
        }
        let path = NSBezierPath()
        path.move(to: CGPoint(x: rect.minX + topRadius, y: rect.minY))
        path.line(to: CGPoint(x: rect.maxX - topRadius, y: rect.minY))
        if topRadius > 0 {
            path.appendArc(from: CGPoint(x: rect.maxX, y: rect.minY),
                           to: CGPoint(x: rect.maxX, y: rect.minY + topRadius), radius: topRadius)
        }
        path.line(to: CGPoint(x: rect.maxX, y: rect.maxY - bottomRadius))
        if bottomRadius > 0 {
            path.appendArc(from: CGPoint(x: rect.maxX, y: rect.maxY),
                           to: CGPoint(x: rect.maxX - bottomRadius, y: rect.maxY), radius: bottomRadius)
        }
        path.line(to: CGPoint(x: rect.minX + bottomRadius, y: rect.maxY))
        if bottomRadius > 0 {
            path.appendArc(from: CGPoint(x: rect.minX, y: rect.maxY),
                           to: CGPoint(x: rect.minX, y: rect.maxY - bottomRadius), radius: bottomRadius)
        }
        path.line(to: CGPoint(x: rect.minX, y: rect.minY + topRadius))
        if topRadius > 0 {
            path.appendArc(from: CGPoint(x: rect.minX, y: rect.minY),
                           to: CGPoint(x: rect.minX + topRadius, y: rect.minY), radius: topRadius)
        }
        path.close()
        return path
    }

    private func drawReason(at point: CGPoint, in context: CGContext) {
        if let reason {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
            (reason as NSString).draw(at: CGPoint(x: point.x, y: point.y - 24), withAttributes: [.font: NSFont.systemFont(ofSize: 12), .foregroundColor: NSColor.secondaryLabelColor])
            NSGraphicsContext.restoreGraphicsState()
        }
    }
}

@MainActor
private func formulaAccessibilityLabel(_ prepared: PreparedMathBlock) -> String {
    func singleLine(_ text: String) -> String {
        text.replacingOccurrences(of: "\r\n", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\r", with: " ")
    }
    var label = L10n.string("Formula: %@", singleLine(prepared.block.latex))
    if let reason = prepared.reason { label += " — " + singleLine(reason) }
    return label
}

@MainActor
private final class FormulaAccessibilityGeometry {
    weak var host: DiagramTextView?
    var item: NoteMath
    init(_ item: NoteMath, host: DiagramTextView) {
        self.item = item; self.host = host
    }
    func frame() -> NSRect { host?.formulaAccessibilityFrame(item) ?? .zero }
}

@MainActor
final class FormulaAccessibilityElement: NSAccessibilityElement {
    private nonisolated let geometry: FormulaAccessibilityGeometry
    var item: NoteMath {
        get { geometry.item }
        set { geometry.item = newValue }
    }
    init(_ item: NoteMath, host: DiagramTextView) {
        geometry = FormulaAccessibilityGeometry(item, host: host)
        super.init()
        setAccessibilityParent(host); setAccessibilityRole(.image)
    }
    override func accessibilityFrame() -> NSRect {
        let geometry = geometry
        return MainActor.assumeIsolated { geometry.frame() }
    }
}

private struct TableMathIdentity: Hashable {
    let block: UInt64
    let cell: Int
    let formula: Int
}

struct AccessibilityHitResult: @unchecked Sendable {
    let value: Any?
}

extension NSView {
    @MainActor func cachedFormulaAccessibility(at point: NSPoint) -> NSAccessibilityElement? {
        var ancestor = superview
        while let view = ancestor {
            if let host = view as? DiagramTextView { return host.formulaAccessibilityElement(at: point) }
            ancestor = view.superview
        }
        return nil
    }
}

/// 原生滚动区可能直接接到窗口的命中查询，转给宿主缓存的公式对象；
/// 复用共享 `AxisLockedScrollView(.horizontal)` 仅处理横向滚动，避免与外层文档垂直滚动冲突。
final class FormulaScrollView: AxisLockedScrollView {
    init(frame frameRect: NSRect = .zero) {
        super.init(axis: .horizontal, frame: frameRect)
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
    }

    override func accessibilityHitTest(_ point: NSPoint) -> Any? {
        let hit = MainActor.assumeIsolated { AccessibilityHitResult(value: cachedFormulaAccessibility(at: point)) }
        return hit.value ?? super.accessibilityHitTest(point)
    }
}

@MainActor
private final class TableFormulaAccessibilityGeometry {
    weak var host: DiagramTextView?
    weak var media: MediaView?
    let row: Int
    let column: Int
    let formulaIndex: Int

    init(host: DiagramTextView, media: MediaView, row: Int, column: Int, formulaIndex: Int) {
        self.host = host; self.media = media
        self.row = row; self.column = column; self.formulaIndex = formulaIndex
    }

    func update(media: MediaView) { self.media = media }

    func frame() -> NSRect {
        guard let host, let media, !media.isHidden,
              let frame = media.formulaFrame(row: row, column: column, formulaIndex: formulaIndex),
              let window = host.window else { return .zero }
        let local = media.convert(frame, from: media.tableCanvasView)
        guard media.visibleRect.intersects(local) else { return .zero }
        return window.convertToScreen(media.convert(local, to: nil))
    }
}

@MainActor
final class TableFormulaAccessibilityElement: NSAccessibilityElement {
    private nonisolated let geometry: TableFormulaAccessibilityGeometry

    init(host: DiagramTextView, media: MediaView, row: Int, column: Int, formulaIndex: Int,
         prepared: PreparedMathBlock) {
        geometry = TableFormulaAccessibilityGeometry(host: host, media: media, row: row, column: column,
                                                     formulaIndex: formulaIndex)
        super.init()
        setAccessibilityParent(host); setAccessibilityRole(.image)
        update(prepared: prepared)
    }

    func update(prepared: PreparedMathBlock) {
        setAccessibilityLabel(formulaAccessibilityLabel(prepared))
        setAccessibilityHelp(prepared.reason)
    }

    func update(media: MediaView, prepared: PreparedMathBlock) {
        geometry.update(media: media)
        update(prepared: prepared)
    }

    override func accessibilityFrame() -> NSRect {
        let geometry = geometry
        return MainActor.assumeIsolated { geometry.frame() }
    }
}

@MainActor
final class DiagramTextView: NSTextView {
    let linkCompletion = LinkCompletion()
    var onLinkCompletionState: ((Bool) -> Void)?
    var onCommandLink: ((Int) -> Void)?
    private var lineRevealHighlightView: LineRevealHighlightView?
    private var linkHoverTrackingArea: NSTrackingArea?
    private var linkHoverCursorActive = false

    #if DEBUG
    var lineHighlightVisible: Bool {
        guard let overlay = lineRevealHighlightView else { return false }
        return !overlay.isHidden && overlay.alphaValue > 0.01
    }

    var activeLineHighlightRange: NSRange? {
        lineRevealHighlightView?.targetDisplayRange
    }

    var lineHighlightFrame: CGRect {
        lineRevealHighlightView?.frame ?? .zero
    }
    #endif

    func flashLineHighlight(displayRange: NSRange) {
        let clampedStart = min(max(0, displayRange.location), sourceUTF16Length)
        let clampedEnd = min(max(clampedStart, NSMaxRange(displayRange)), sourceUTF16Length)
        let endProbe = clampedEnd > clampedStart ? clampedEnd - 1 : clampedStart
        guard let startRect = characterLineRect(at: clampedStart, ensureLayout: true) else { return }
        let endRect = characterLineRect(at: endProbe, ensureLayout: true) ?? startRect
        let minY = min(startRect.minY, endRect.minY)
        let maxY = max(startRect.maxY, endRect.maxY)
        let contentX = max(4, textContainerInset.width - 8)
        let contentWidth = max(24, bounds.width - contentX * 2)
        let bandRect = CGRect(
            x: contentX,
            y: max(0, minY - 2),
            width: contentWidth,
            height: max(18, (maxY - minY) + 4)
        )
        let overlay: LineRevealHighlightView
        if let existing = lineRevealHighlightView {
            overlay = existing
        } else {
            let created = LineRevealHighlightView(frame: bandRect)
            addSubview(created)
            lineRevealHighlightView = created
            overlay = created
        }
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        #if DEBUG
        overlay.targetDisplayRange = NSRange(location: clampedStart, length: clampedEnd - clampedStart)
        #endif
        overlay.show(
            rect: bandRect,
            dark: dark,
            increasedContrast: increasedContrast
        )
    }

    func cancelLineHighlight() {
        lineRevealHighlightView?.cancel()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = linkHoverTrackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        linkHoverTrackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        updateInteractiveLinkCursor(for: event)
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        if linkHoverCursorActive {
            linkHoverCursorActive = false
            NSCursor.iBeam.set()
        }
    }

    override func flagsChanged(with event: NSEvent) {
        super.flagsChanged(with: event)
        updateInteractiveLinkCursor(for: event)
    }

    /// 统一悬停光标反馈：阅读态悬停 `.wiki`/`.link`/`.tag` 与编辑/源码态按住 `⌘` 悬停 `.wiki`/`.link` 均呈手形光标。
    func updateInteractiveLinkCursor(for event: NSEvent) {
        guard !isPlainTextDocument, !compositionActive, window != nil else {
            if linkHoverCursorActive {
                linkHoverCursorActive = false
                NSCursor.iBeam.set()
            }
            return
        }
        let shouldShowHand: Bool
        if isReading {
            if let pos = knowledgeCharacter(at: event) {
                let mask = SourceStyleMask(rawValue: sourceStyling?.mask(at: pos) ?? 0)
                shouldShowHand = mask.containsAny([.wiki, .link, .tag])
            } else {
                shouldShowHand = false
            }
        } else if event.modifierFlags.contains(.command) {
            if let pos = knowledgeCharacter(at: event) {
                let mask = SourceStyleMask(rawValue: sourceStyling?.mask(at: pos) ?? 0)
                shouldShowHand = mask.containsAny([.wiki, .link])
            } else {
                shouldShowHand = false
            }
        } else {
            shouldShowHand = false
        }
        if shouldShowHand {
            linkHoverCursorActive = true
            NSCursor.pointingHand.set()
        } else if linkHoverCursorActive {
            linkHoverCursorActive = false
            NSCursor.iBeam.set()
        }
    }

    override func moveUp(_ sender: Any?) {
        if !enterHiddenTypographyLine(up: true) { super.moveUp(sender) }
    }

    override func moveDown(_ sender: Any?) {
        if !enterHiddenTypographyLine(up: false) { super.moveDown(sender) }
    }

    override func keyDown(with event: NSEvent) {
        if !isReading { editingCoordinator?.userDidInteract() }
        if !isReading, isEditable, linkCompletion.keyDown(event, in: self) { return }
        if event.modifierFlags.contains(.command) { linkCompletion.close() }
        super.keyDown(with: event)
    }

    func knowledgeCharacter(at event: NSEvent) -> Int? {
        let point = convert(event.locationInWindow, from: nil)
        let insertion = characterIndexForInsertion(at: point)
        if let window, insertion != NSNotFound {
            let screenPoint = window.convertPoint(toScreen: event.locationInWindow)
            for position in [insertion, insertion - 1] where (0..<sourceUTF16Length).contains(position) {
                let rect = firstRect(forCharacterRange: NSRange(location: position, length: 1), actualRange: nil)
                if rect.insetBy(dx: 0, dy: -1).contains(screenPoint) { return position }
            }
            // 非活动实时预览行存在零宽占位符（如 [[目标|别名]] 的隐藏前缀），insertion 可能落于零宽段首，沿本行向两侧跳过零宽字符兜底命中。
            if sourceUTF16Length > 0 {
                let clamped = min(max(0, insertion), sourceUTF16Length - 1)
                let lineRange = (string as NSString).lineRange(for: NSRange(location: clamped, length: 0))
                if shouldUseLivePreview(for: lineRange) {
                    let lineEnd = min(NSMaxRange(lineRange), sourceUTF16Length)
                    let forwardLimit = min(lineEnd, clamped + 128)
                    for position in clamped..<forwardLimit {
                        let rect = firstRect(forCharacterRange: NSRange(location: position, length: 1), actualRange: nil)
                        if !rect.isEmpty, rect.insetBy(dx: 0, dy: -1).contains(screenPoint) { return position }
                    }
                    let backwardLimit = max(lineRange.location, clamped - 128)
                    for position in stride(from: clamped - 1, through: backwardLimit, by: -1) where position >= 0 {
                        let rect = firstRect(forCharacterRange: NSRange(location: position, length: 1), actualRange: nil)
                        if !rect.isEmpty, rect.insetBy(dx: 0, dy: -1).contains(screenPoint) { return position }
                    }
                }
            }
        }
        return layoutKnowledgeCharacter(at: point)
    }

    private func layoutKnowledgeCharacter(at point: CGPoint) -> Int? {
        guard let manager = textLayoutManager,
              let content = manager.textContentManager,
              sourceUTF16Length > 0 else { return nil }
        let local = CGPoint(x: point.x - textContainerInset.width, y: point.y - textContainerInset.height)
        guard let fragment = manager.textLayoutFragment(for: local),
              let elementLocation = fragment.textElement?.elementRange?.location else { return nil }
        let fragStart = content.offset(from: content.documentRange.location, to: elementLocation)
        guard fragStart >= 0, fragStart < sourceUTF16Length else { return nil }
        let fragOrigin = fragment.layoutFragmentFrame.origin
        let pointInFragment = CGPoint(x: local.x - fragOrigin.x, y: local.y - fragOrigin.y)
        for lineFragment in fragment.textLineFragments {
            let lineBounds = lineFragment.typographicBounds
            guard lineBounds.insetBy(dx: 0, dy: -1).contains(pointInFragment) else { continue }
            let lineRange = lineFragment.characterRange
            guard lineRange.length > 0 else { continue }
            let attr = lineFragment.attributedString
            let lineEnd = min(NSMaxRange(lineRange), attr.length)
            guard lineEnd > lineRange.location else { continue }
            let rawNS = attr.string as NSString
            let xInLine = pointInFragment.x - lineBounds.minX
            for localIdx in lineRange.location..<lineEnd {
                let ch = rawNS.character(at: localIdx)
                if ch == 0x0A || ch == 0x0D || ch == 0x2060 { continue }
                let startX = lineFragment.locationForCharacter(at: localIdx).x
                var endX = lineFragment.locationForCharacter(at: localIdx + 1).x
                if endX <= startX + 0.5 && localIdx + 1 >= lineEnd {
                    endX = lineBounds.width
                }
                let minX = min(startX, endX)
                let maxX = max(startX, endX)
                guard maxX > minX + 0.01 else { continue }
                if xInLine >= minX && xInLine <= maxX {
                    let absolute = fragStart + localIdx
                    if (0..<sourceUTF16Length).contains(absolute) {
                        return absolute
                    }
                }
            }
        }
        return nil
    }

    private let noteUndo = UndoManager()
    override var undoManager: UndoManager? { isReading ? super.undoManager : noteUndo }
    override func copy(_ sender: Any?) {
        if isReading {
            _ = writeSelection(to: .general, types: [.string])
        } else { super.copy(sender) }
    }
    override var writablePasteboardTypes: [NSPasteboard.PasteboardType] {
        isReading ? [.string] : super.writablePasteboardTypes
    }
    override func writeSelection(to pasteboard: NSPasteboard, types: [NSPasteboard.PasteboardType]) -> Bool {
        guard isReading else { return super.writeSelection(to: pasteboard, types: types) }
        guard types.contains(.string), let text = selectionPlainText() else { return false }
        pasteboard.clearContents()
        return pasteboard.setString(text, forType: .string)
    }
    override func writeSelection(to pasteboard: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        guard isReading else { return super.writeSelection(to: pasteboard, type: type) }
        guard type == .string, let text = selectionPlainText() else { return false }
        return pasteboard.setString(text, forType: .string)
    }
    override func setSelectedRanges(_ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        redrawInlineMath()
    }
    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder(); redrawInlineMath()
        if accepted { onPaneActivate?() }
        UndoMenuState.scheduleRefresh()
        return accepted
    }
    override func resignFirstResponder() -> Bool {
        linkCompletion.close()
        // 组合中输入法把标记文本留在存储里；交还第一响应者时先结束组合，
        // 否则 hasMarkedText() 不再变化，文档会停在 marked 并拒绝保存。
        finishComposition()
        let accepted = super.resignFirstResponder(); redrawInlineMath()
        UndoMenuState.scheduleRefresh()
        return accepted
    }
    /// 保留已显示的组合正文，再结束输入法会话；文档切换和失焦共用同一收尾顺序。
    func finishComposition() {
        tableEditor.cellEditor.finishComposition()
        guard hasMarkedText() else { return }
        unmarkText()
        inputContext?.discardMarkedText()
    }
    @objc func redrawInlineMath() {
        for formula in inlineMathViews {
            formula.subviews.forEach { $0.needsDisplay = true }
            if formula.attachment.wide { formula.scroll.documentView?.needsDisplay = true }
        }
    }
    let editorActions = EditorActions()
    lazy var tableEditor = TableEditorController(host: self)
    var inlineMath: [Int: InlineMathAttachment] = [:]
    var sortedInlineMathLocations: [Int] = []
    var inlineMathViews: [InlineMathView] = []
    var inlineMathInvalidation: NSRange?
    var editingMathBlocks: [EditingMathBlock] = []
    var expandedMath: Set<MathIdentity> = []
    private var accessibleFormulas: [NoteMath] = []
    private var formulaAccessibility: [MathIdentity: FormulaAccessibilityElement] = [:]
    private var readingAccessibilityChildren: [Any] = []
    private var tableFormulaAccessibility: [TableMathIdentity: TableFormulaAccessibilityElement] = [:]
    private var accessibilityChildrenBuilt = false
    private(set) var formulaAccessibilityBuildCount = 0
    /// 嵌入卡片里的正文没有自己的滚动容器，不能借用宿主窗口的滚动几何。
    var isEmbedded = false
    /// 零水平内边距容器（如 Agent 侧栏消息正文）齐平绘制顶层代码块卡片，防止左右外溢。
    var flushCodeBlockCards = false
    #if DEBUG
    /// 测试环境禁用落入 NSTextView.mouseDown 模态追踪，避免无头宿主无硬件 mouseUp 时无限阻塞。
    var suppressSuperMouseDownForTesting = false
    var suppressedSuperMouseDownCountForTesting = 0
    #endif
    var embeddedTerminalSelection: (() -> SendToTerminalSelection.Selection?)?
    /// 点击或成为第一响应者时同步激活所属正文分栏。
    var onPaneActivate: (() -> Void)?
    private var hostScroll: DiagramScrollView? {
        guard !isEmbedded, let scroll = enclosingScrollView as? DiagramScrollView else { return nil }
        return scroll
    }
    var formulaScrollerStyle: NSScroller.Style {
        isEmbedded ? NSScroller.preferredScrollerStyle
            : enclosingScrollView?.scrollerStyle ?? NSScroller.preferredScrollerStyle
    }
    var bodyFontSize: Double = 15
    var bodyFontFamily: String?
    var codeFontFamily: String?

    func updateColumnInset(availableWidth: CGFloat? = nil) {
        guard !isEmbedded else { return }
        let available = availableWidth ?? hostScroll?.stableContentWidth ?? bounds.width
        guard available > 0.5 else { return }
        let isMmd = isMermaidDocument
        let inset = ReadingColumnLayout.horizontalInset(
            availableWidth: available, fontSize: bodyFontSize, isMmd: isMmd, isEmbedded: isEmbedded)
        if abs(textContainerInset.width - inset) > 0.25 {
            textContainerInset = NSSize(width: inset, height: textContainerInset.height)
            needsLayout = true
            needsDisplay = true
        }
    }

    var layoutContentWidth: CGFloat {
        let available = isEmbedded ? bounds.width
            : (enclosingScrollView as? DiagramScrollView)?.stableContentWidth ?? bounds.width
        return max(120, available - textContainerInset.width * 2)
    }
    /// 滚动容器和正文都完成排布后才排图；真实窄宽度同样满足，不会永久等待。
    var hasSettledContentWidth: Bool {
        guard bounds.width > 0.5 else { return false }
        if isEmbedded { return true }
        return (enclosingScrollView as? DiagramScrollView)?.hasSettledWidth ?? true
    }
    var formulaTooltips: [NSView.ToolTipTag: String] = [:]
    var mathViews: [MathBlockView] = [] { didSet { mathParagraphs.removeAll(keepingCapacity: true) } }
    var mathParagraphs: [Int: MathBlockView] = [:]
    var isReading = false
    weak var readingCoordinator: ReadingText.Coordinator?
    weak var editingCoordinator: NoteText.EditorCoordinator?
    var readingFinder: ReadingTextFinderClient?

    func ensureReadingFinder() -> ReadingTextFinderClient {
        if let readingFinder { return readingFinder }
        let client = ReadingTextFinderClient(textView: self)
        readingFinder = client
        return client
    }

    func readingFinderWillChangeContent() {
        readingFinder?.willChangeContent()
    }

    func readingFinderDidUpdateContent() {
        readingFinder?.didUpdateContent()
    }
    var representedPath = ""
    var representedFileKindOverride: FileKind?
    var representedSyntaxLanguageOverride: String?
    var isStandaloneDocument = false
    var effectiveFileKind: FileKind {
        representedFileKindOverride ?? HortusFile.kind(for: representedPath) ?? .markdown
    }
    var isPlainTextDocument: Bool { effectiveFileKind == .plainText }
    var isMermaidDocument: Bool { effectiveFileKind == .mermaid }
    var isMarkdownDocument: Bool { effectiveFileKind == .markdown }
    var effectivePlainTextSyntaxLanguage: String? {
        guard isPlainTextDocument else { return nil }
        if let override = representedSyntaxLanguageOverride { return override }
        return isStandaloneDocument
            ? HortusFile.standaloneSyntaxLanguage(for: representedPath)
            : HortusFile.syntaxLanguage(for: representedPath)
    }
    var representedDocument: ObjectIdentifier?
    private var diagramViewportAnchor: (ordinal: UInt32, nodeID: String, screen: ScenePoint)?
    private(set) var lastInstallRestoredDiagramViewport = false
    var sourceTypingAttributes: [NSAttributedString.Key: Any]?
    weak var sourceStyling: SourceStyling?
    override var typingAttributes: [NSAttributedString.Key: Any] {
        get { compositionActive ? super.typingAttributes : sourceTypingAttributes ?? super.typingAttributes }
        set { super.typingAttributes = compositionActive ? newValue : sourceTypingAttributes ?? newValue }
    }
    var diagramStorage: DiagramContentStorage?
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        #if DEBUG
        if window == nil { cancelFindBarMonitor() }
        #endif
        NotificationCenter.default.removeObserver(self, name: NSWindow.didBecomeKeyNotification, object: nil)
        NotificationCenter.default.removeObserver(self, name: NSWindow.didResignKeyNotification, object: nil)
        if let window {
            for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
                NotificationCenter.default.addObserver(self, selector: #selector(redrawInlineMath), name: name, object: window)
            }
        }
        readingCoordinator?.didMoveToWindow()
        editingCoordinator?.didMoveToWindow()
    }
    /// 将相对视口顶部的目标偏移限制在安全可视区间内，确保目标行始终与视口相交且不跑偏到屏外。
    static func clampedViewportOffset(_ offset: CGFloat, targetHeight: CGFloat, viewportHeight: CGFloat) -> CGFloat {
        let minVisible = min(24, max(0, targetHeight))
        let minOffset = -(max(0, targetHeight - minVisible))
        let maxOffset = max(0, viewportHeight - minVisible)
        return min(max(offset, minOffset), maxOffset)
    }

    /// 统一判断是否为左键、无修饰键双击手势（供阅读态正文、公式、代码块、表格、图片、Mermaid 与嵌入卡片共用）。
    static func isUnmodifiedDoubleClick(_ event: NSEvent) -> Bool {
        event.type == .leftMouseDown
            && event.clickCount == 2
            && event.modifierFlags.intersection([.shift, .command, .option, .control]).isEmpty
    }

    /// 当前滚动容器顶部安全区（浮动玻璃顶栏）内边距。
    var scrollTopInset: CGFloat {
        enclosingScrollView?.contentInsets.top ?? 0
    }

    var scrollBottomInset: CGFloat {
        enclosingScrollView?.contentInsets.bottom ?? 0
    }

    /// 静止回到文首时的 `clipView.bounds.origin.y`（扣除顶栏安全内边距后为 `-scrollTopInset`）。
    var minScrollY: CGFloat {
        -scrollTopInset
    }

    var maxScrollY: CGFloat {
        guard let scroll = enclosingScrollView else { return 0 }
        return max(minScrollY, frame.height + scrollBottomInset - scroll.contentView.bounds.height)
    }

    /// 扣除悬浮顶栏与底栏安全内边距后的有效可视视口（文档坐标系）。
    var effectiveVisibleRect: CGRect {
        guard let scroll = enclosingScrollView else { return visibleRect }
        let clip = scroll.contentView.bounds
        let insets = scroll.contentInsets
        return CGRect(
            x: clip.minX + insets.left,
            y: clip.minY + insets.top,
            width: max(0, clip.width - insets.left - insets.right),
            height: max(0, clip.height - insets.top - insets.bottom)
        )
    }

    /// 计算任意文档坐标矩形相对当前有效视口顶部的安全垂直偏移（不在可视区内返回 nil）。
    func viewportOffsetForRect(_ rectInSelf: CGRect) -> CGFloat? {
        let visible = effectiveVisibleRect
        guard visible.height > 1, rectInSelf.height > 0 else { return nil }
        guard rectInSelf.maxY > visible.minY + 0.5, rectInSelf.minY < visible.maxY - 0.5 else { return nil }
        return Self.clampedViewportOffset(rectInSelf.minY - visible.minY, targetHeight: rectInSelf.height, viewportHeight: visible.height)
    }

    /// 计算 `characterLineRect(at:ensureLayout:true)` 使用的局部排版窗口，大文档严禁从字符 0 全前缀排版。
    static func layoutWindowRange(for position: Int, length: Int, fullDocumentThreshold: Int = 65536,
                                  hasBlockMath: Bool = false, radius: Int = 2048) -> NSRange {
        guard length > 0 else { return NSRange(location: 0, length: 0) }
        _ = hasBlockMath
        if length < fullDocumentThreshold {
            return NSRange(location: 0, length: length)
        }
        let clamped = min(max(0, position), length)
        let start = max(0, clamped - radius)
        let end = min(length, clamped + radius)
        return NSRange(location: start, length: max(0, end - start))
    }

    #if DEBUG
    private(set) var lastEnsureLayoutRange: NSRange?
    #endif

    /// 返回字符偏移所在精确视觉行的文档坐标矩形（若落在折叠图表/媒体内部则回退至块首段）。
    func characterLineRect(at position: Int, ensureLayout: Bool = false) -> CGRect? {
        let clampedPosition = min(max(0, position), sourceUTF16Length)
        guard let manager = textLayoutManager, let content = manager.textContentManager,
              let location = content.location(content.documentRange.location, offsetBy: clampedPosition) else { return nil }
        if ensureLayout {
            let window = Self.layoutWindowRange(
                for: clampedPosition,
                length: sourceUTF16Length,
                hasBlockMath: !mathViews.isEmpty
            )
            let startLoc = content.location(content.documentRange.location, offsetBy: window.location) ?? location
            let endLoc = content.location(content.documentRange.location, offsetBy: NSMaxRange(window)) ?? content.documentRange.endLocation
            if let range = NSTextRange(location: startLoc, end: endLoc) {
                #if DEBUG
                lastEnsureLayoutRange = window
                #endif
                manager.ensureLayout(for: range)
            }
        }
        let targetLoc: any NSTextLocation
        if manager.textLayoutFragment(for: location) != nil {
            targetLoc = location
        } else if let block = blocks.first(where: { NSLocationInRange(clampedPosition, $0.range) }),
                  let head = content.location(content.documentRange.location, offsetBy: block.range.location) {
            targetLoc = head
        } else if let media = mediaBlocks.first(where: { NSLocationInRange(clampedPosition, $0.range) }),
                  let head = content.location(content.documentRange.location, offsetBy: media.range.location) {
            targetLoc = head
        } else if let mathBlock = editingMathBlocks.first(where: {
                      !expandedMath.contains($0.item.identity) && NSLocationInRange(clampedPosition, $0.paragraphRange)
                  }),
                  let head = content.location(content.documentRange.location, offsetBy: mathBlock.paragraphRange.location) {
            targetLoc = head
        } else {
            targetLoc = location
        }
        guard let fragment = manager.textLayoutFragment(for: targetLoc) else { return nil }
        if let noteFragment = fragment as? NoteLayoutFragment, noteFragment.replacement != nil {
            return fragment.layoutFragmentFrame.offsetBy(dx: textContainerInset.width, dy: textContainerInset.height)
        }
        let fragmentOrigin = CGPoint(x: fragment.layoutFragmentFrame.minX + textContainerInset.width,
                                     y: fragment.layoutFragmentFrame.minY + textContainerInset.height)
        let local = content.offset(from: fragment.rangeInElement.location, to: targetLoc)
        if let line = fragment.textLineFragments.first(where: {
            NSLocationInRange(local, $0.characterRange) || local == NSMaxRange($0.characterRange)
        }) {
            return line.typographicBounds.offsetBy(dx: fragmentOrigin.x, dy: fragmentOrigin.y)
        }
        return fragment.layoutFragmentFrame.offsetBy(dx: textContainerInset.width, dy: textContainerInset.height)
    }

    /// 仅当目标字符所在行当前处于可视区内时，返回其相对有效视口顶部的精确垂直偏移。
    func viewportOffsetForCharacter(at position: Int) -> CGFloat? {
        let visible = effectiveVisibleRect
        guard visible.height > 1, let target = characterLineRect(at: position, ensureLayout: false),
              target.height > 0 else { return nil }
        guard target.maxY > visible.minY + 0.5, target.minY < visible.maxY - 0.5 else { return nil }
        return Self.clampedViewportOffset(target.minY - visible.minY, targetHeight: target.height, viewportHeight: visible.height)
    }

    /// 采集当前可视区顶部稳定正文行相对有效视口顶部的垂直偏移，供保锚与离屏光标切态复用。
    func visibleViewportAnchor(excluding ranges: [NSRange] = []) -> (location: Int, offset: CGFloat)? {
        let visible = effectiveVisibleRect
        guard visible.height > 1, visible.minY > 0.5, sourceUTF16Length > 0 else { return nil }
        let activeTableStart = (!isReading && tableEditor.isActive) ? tableEditor.activeProjectedRange?.location : nil
        let x = textContainerInset.width + 1
        let probes = [visible.minY + 4, visible.minY + 24, visible.minY + 64, visible.midY, visible.maxY - 24]
        var fallback: (location: Int, offset: CGFloat)?
        for y in probes where y >= visible.minY && y <= visible.maxY {
            let pos = characterIndexForInsertion(at: CGPoint(x: x, y: y))
            guard pos != NSNotFound, pos >= 0, pos < sourceUTF16Length else { continue }
            if let activeTableStart, pos >= activeTableStart { continue }
            guard let rect = characterLineRect(at: pos, ensureLayout: false),
                  !rect.isEmpty, rect.maxY > visible.minY + 0.5, rect.minY < visible.maxY - 0.5 else { continue }
            let offset = rect.minY - visible.minY
            let inReplacingBlock = ranges.contains { NSLocationInRange(pos, $0) }
            if !inReplacingBlock { return (pos, offset) }
            if fallback == nil { fallback = (pos, offset) }
        }
        if let fallback { return fallback }
        if activeTableStart != nil { return nil }
        if let manager = textLayoutManager, let content = manager.textContentManager,
           let start = manager.textViewportLayoutController.viewportRange?.location {
            var found: (Int, CGFloat)?
            manager.enumerateTextLayoutFragments(from: start, options: []) { fragment in
                let rect = fragment.layoutFragmentFrame.offsetBy(dx: self.textContainerInset.width, dy: self.textContainerInset.height)
                if !rect.isEmpty, rect.maxY > visible.minY + 0.5, rect.minY < visible.maxY - 0.5 {
                    let pos = content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location)
                    if pos >= 0, pos < self.sourceUTF16Length {
                        found = (pos, rect.minY - visible.minY)
                        return false
                    }
                }
                return true
            }
            return found
        }
        return nil
    }

    /// 仅按参考字符位置与相对偏移调整滚动位置，不改写当前选区。
    func restoreViewportAnchor(location: Int, offset: CGFloat) {
        guard let scroll = enclosingScrollView else { return }
        let clip = scroll.contentView
        for _ in 0..<3 {
            layoutSubtreeIfNeeded()
            guard let target = characterLineRect(at: location, ensureLayout: true),
                  !target.isEmpty else { break }
            let desiredY = min(maxScrollY, max(minScrollY, target.minY - offset - scrollTopInset))
            if abs(desiredY - clip.bounds.origin.y) <= 0.25 { break }
            clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: desiredY))
            scroll.reflectScrolledClipView(clip)
        }
    }

    /// 先迁移原生视口，再按实际片段定位；避免长文的估算高度把目标夹在可视区外。
    func revealCharacter(at position: Int, length: Int = 0, alignTop: Bool = false, viewportOffset: CGFloat? = nil) {
        let clampedPosition = min(max(0, position), sourceUTF16Length)
        let clampedLength = min(max(0, length), max(0, sourceUTF16Length - clampedPosition))
        setSelectedRange(NSRange(location: clampedPosition, length: clampedLength))
        guard textLayoutManager?.textContentManager != nil else { return }
        _ = characterLineRect(at: clampedPosition, ensureLayout: true)
        needsLayout = true; layoutSubtreeIfNeeded()
        if (alignTop || viewportOffset != nil), let scroll = enclosingScrollView {
            let clip = scroll.contentView
            let viewportHeight = effectiveVisibleRect.height
            let defaultTopPadding = min(40, max(16, viewportHeight * 0.08))
            for _ in 0..<3 {
                let ensured = characterLineRect(at: clampedPosition, ensureLayout: true)
                needsLayout = true; layoutSubtreeIfNeeded()
                guard let target = characterLineRect(at: clampedPosition, ensureLayout: false) ?? ensured else { break }
                let minY = minScrollY
                let maxY = maxScrollY
                let desiredY: CGFloat
                if clampedPosition >= sourceUTF16Length && viewportOffset == nil {
                    desiredY = maxY
                } else {
                    let offset = viewportOffset.map {
                        Self.clampedViewportOffset($0, targetHeight: target.height, viewportHeight: viewportHeight)
                    } ?? defaultTopPadding
                    desiredY = min(maxY, max(minY, target.minY - offset - scrollTopInset))
                }
                if abs(clip.bounds.origin.y - desiredY) <= 0.5 { break }
                clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: desiredY))
                scroll.reflectScrolledClipView(clip)
            }
            return
        }
        scrollRangeToVisible(selectedRange())
        needsLayout = true; layoutSubtreeIfNeeded()
        scrollRangeToVisible(selectedRange())
        for _ in 0..<2 {
            guard let target = characterLineRect(at: clampedPosition, ensureLayout: false) else { break }
            guard !visibleRect.intersects(target) else { break }
            _ = scrollToVisible(target)
        }
    }
    /// 光标停在图块源码里时只更新绘制状态；不请求排版、也不重建场景。
    func applySourceHighlight(caret: Int) {
        guard !isReading else {
            for view in diagramViews.values { view.highlightedNodeID = nil }
            return
        }
        let source = string as NSString
        for (ordinal, view) in diagramViews {
            guard let block = blocks.first(where: { $0.ordinal == ordinal }), block.prepared != nil,
                  caret != NSNotFound, NSLocationInRange(caret, block.range) else {
                view.highlightedNodeID = nil
                continue
            }
            view.highlightedNodeID = sourceNode(caret: caret, block: block, source: source)
        }
    }

    private func sourceNode(caret: Int, block: NoteDiagram, source: NSString) -> String? {
        guard let prepared = block.prepared else { return nil }
        var direct: (id: String, length: Int)?
        for hit in prepared.scene.hitRegions {
            guard let range = prepared.sourceRanges[hit.nodeId], NSLocationInRange(caret, range) else { continue }
            if direct == nil || range.length < direct!.length { direct = (hit.nodeId, range.length) }
        }
        if let direct { return direct.id }
        let location = min(max(0, caret), max(0, source.length - 1))
        let caretLine = source.lineRange(for: NSRange(location: location, length: 0))
        let caretIndent = indentation(in: source, lineStart: caretLine.location)
        let blockEnd = min(source.length, NSMaxRange(block.range))
        var best: (id: String, indent: Int, start: Int)?
        // 祖先后备只可能是折叠节点：其后代源码按前缀缩进顺序排在它下面。
        for hit in prepared.scene.hitRegions where hit.collapsed {
            guard let range = prepared.sourceRanges[hit.nodeId] else { continue }
            let line = source.lineRange(for: NSRange(location: range.location, length: 0))
            guard line.location < caretLine.location else { continue }
            let indent = indentation(in: source, lineStart: line.location)
            guard indent < caretIndent,
                  caret < subtreeEnd(in: source, lineStart: line.location, indent: indent, end: blockEnd) else { continue }
            if let current = best {
                if indent > current.indent || (indent == current.indent && line.location > current.start) {
                    best = (hit.nodeId, indent, line.location)
                }
            } else { best = (hit.nodeId, indent, line.location) }
        }
        return best?.id
    }

    private func indentation(in source: NSString, lineStart: Int) -> Int {
        var column = 0, position = lineStart
        while position < source.length {
            let character = source.character(at: position)
            if character == 0x20 { column += 1 }
            else if character == 0x09 { column += 4 }
            else { break }
            position += 1
        }
        return column
    }

    /// 缩进树里折叠节点的子树止于下一个同级或更浅的行。
    private func subtreeEnd(in source: NSString, lineStart: Int, indent: Int, end: Int) -> Int {
        var position = NSMaxRange(source.lineRange(for: NSRange(location: lineStart, length: 0)))
        while position < end {
            let line = source.lineRange(for: NSRange(location: position, length: 0))
            let text = source.substring(with: line).trimmingCharacters(in: .whitespacesAndNewlines)
            if !text.isEmpty, indentation(in: source, lineStart: line.location) <= indent { return line.location }
            if NSMaxRange(line) <= position { break }
            position = NSMaxRange(line)
        }
        return end
    }

    convenience init(diagramLayout: Bool) {
        let content = DiagramContentStorage()
        content.textStorage = NSTextStorage()
        let manager = NSTextLayoutManager()
        content.addTextLayoutManager(manager)
        let container = NSTextContainer(size: CGSize(width: 700, height: CGFloat.greatestFiniteMagnitude))
        manager.textContainer = container
        self.init(frame: .zero, textContainer: container)
        diagramStorage = content
        content.editor = self
        isAutomaticQuoteSubstitutionEnabled = false
        isAutomaticDashSubstitutionEnabled = false
        isAutomaticTextReplacementEnabled = false
        isAutomaticSpellingCorrectionEnabled = false
        isAutomaticTextCompletionEnabled = false
        isContinuousSpellCheckingEnabled = false
        usesFindBar = true
        usesAdaptiveColorMappingForDarkAppearance = true
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(contrastChanged), name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(contrastChanged), name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
        #if DEBUG && HORTUS_DEBUG_INSPECTION
        EditorCommandInspection.track(self)
        #endif
    }
    // 显式自检参数仅模拟正文的高对比度颜色，不改系统辅助功能设置。
    static var simulateHighContrast: Bool {
        #if DEBUG
        ProcessInfo.processInfo.arguments.contains("--simulate-high-contrast")
        #else
        false
        #endif
    }
    var contrastForInspection = DiagramTextView.simulateHighContrast {
        didSet { onWidthOrThemeChange?() }
    }
    var increasedContrast: Bool {
        MacTextUtilities.increasedContrast(for: self, override: contrastForInspection)
    }
    @objc private func contrastChanged() { onWidthOrThemeChange?() }
    var sourceUTF16Length = 0
    var blocks: [NoteDiagram] = []
    var diagramViews: [UInt32: DiagramView] = [:]
    var mediaBlocks: [NoteMedia] = []
    var mediaViews: [MediaView] = []
    var mediaProjection: [NSRange] = []
    var editingTypography = EditingTypography()
    var collapsedTypography: [EditingTypography.Block] = []
    var mediaPaintedAt = 0.0
    var diagramPending = false
    var diagramIssue: String?
    #if DEBUG
    /// 验收观察值：只记录调度、取消与完成次数，不参与布局决策。
    var layoutRefreshCount = 0
    var layoutRenderCount = 0
    var layoutCancellationCount = 0
    var minimumDocumentHeightForTesting: CGFloat = 0
    /// 仅验收使用：按当前宽度丢弃旧图锚点，重新做一次初排。
    var onFreshRender: (() async -> Void)?
    #endif
    private var lastStableContentWidth = 0.0
    var onWidthOrThemeChange: (() -> Void)?
    var onToggle: ((UInt32, String) -> Void)?
    var onEditSource: ((UInt32) -> Void)?
    var onSourceRange: ((UInt32, NSRange) -> Void)?
    var onReadingDiagramDoubleClick: ((UInt32) -> Void)?
    var onFocus: ((UInt32) -> Void)?
    var onOpenLink: ((UInt32, String, String?) -> Void)?
    var exportRequestProvider: ((UInt32) -> DiagramExportRequest?)?
    var onCompositionState: ((Bool) -> Void)?
    var onCommit: (() -> Void)?
    /// 嵌入卡片没有外层滚动容器，文档高度变化要通知卡片同步尺寸。
    var onDocumentHeightChange: (() -> Void)?
    /// 嵌入阅读子视图未命中链接/标签/按钮时将双击向上冒泡至父笔记卡片。
    var onEmbeddedDoubleClick: (() -> Void)?
    var embeddedHitsInteractiveElement: ((NSEvent) -> Bool)?
    var expanded: Set<UInt32> = []
    private var installedExpanded: Set<UInt32> = []
    var installedExpandedSnapshot: Set<UInt32> { installedExpanded }
    private(set) var activeEditingLineRanges: [NSRange] = []
    private(set) var livePreviewInvalidationCount = 0
    private(set) var livePreviewInvalidatedCharacters = 0
    private(set) var lastLivePreviewInvalidatedRanges: [NSRange] = []
    private var updatingActiveLines = false
    private var settingMarked = false
    var compositionActive: Bool { settingMarked || hasMarkedText() }
    var sourceMode = false
    var codeCopyButtons: [Int: CodeBlockCopyButton] = [:]
    var pendingExpandedCodeBlock: (oldRange: NSRange, newBlock: EditingTypography.Block)?

    var isLivePreviewDocument: Bool {
        !isReading && !sourceMode && isMarkdownDocument
    }

    /// 执行共享 Rust 格式引擎的单步原子变换：不走 `insertText`（避免触发代码围栏自动扩围等输入钩子），
    /// 走 `shouldChangeText` + `storage.replaceCharacters` + `didChangeText` 保障严格单步原生 Undo 与 Rust 镜像同步；
    /// 当可视化表格原位编辑器激活时自动委派给格内行内格式链路。
    @discardableResult
    func applyFormatAction(_ action: MarkdownFormatAction) -> Bool {
        if !isReading && tableEditor.isActive {
            return tableEditor.applyInlineFormat(action)
        }
        guard isEditable,
              !isReading,
              isMarkdownDocument,
              !compositionActive,
              !hasMarkedText(),
              let storage = textStorage else {
            return false
        }
        if let doc = editingCoordinator?.document,
           doc.readOnlyReason != nil || doc.issue == .recovery || doc.knowledgeRenameLocked || doc.externalFormatLocked {
            return false
        }
        linkCompletion.close()
        let text = storage.string
        let totalLength = storage.length
        let currentSelection = selectedRange()
        let selStart = min(max(0, currentSelection.location), totalLength)
        let selEnd = min(max(selStart, NSMaxRange(currentSelection)), totalLength)
        let edit = applyMarkdownFormat(
            text: text,
            selectionStart: UInt64(selStart),
            selectionEnd: UInt64(selEnd),
            action: action
        )
        guard edit.changed else {
            if window?.firstResponder !== self {
                window?.makeFirstResponder(self)
            }
            return false
        }
        let replaceStart = Int(edit.replaceStart)
        let replaceLength = Int(edit.replaceLength)
        guard replaceStart >= 0,
              replaceLength >= 0,
              replaceStart <= storage.length,
              replaceLength <= storage.length - replaceStart else {
            return false
        }
        let replaceRange = NSRange(location: replaceStart, length: replaceLength)
        editingCoordinator?.userDidInteract()
        breakUndoCoalescing()
        var applied = false
        if shouldChangeText(in: replaceRange, replacementString: edit.replacement) {
            storage.beginEditing()
            storage.replaceCharacters(in: replaceRange, with: edit.replacement)
            storage.endEditing()
            didChangeText()
            applied = true
        }
        breakUndoCoalescing()
        guard applied else { return false }
        undoManager?.setActionName(action.localizedTitle)
        let newTotal = storage.length
        let newStart = min(max(0, Int(edit.selectionStart)), newTotal)
        let newEnd = min(max(newStart, Int(edit.selectionEnd)), newTotal)
        let newSelection = NSRange(location: newStart, length: newEnd - newStart)
        setSelectedRange(newSelection)
        editingCoordinator?.selectionChangedFromFormatAction()
        scrollRangeToVisible(newSelection)
        UndoMenuState.scheduleRefresh()
        if window?.firstResponder !== self {
            window?.makeFirstResponder(self)
        }
        return true
    }

    func setSourceMode(_ enabled: Bool) {
        guard !isReading, isMarkdownDocument, sourceMode != enabled else { return }
        guard !compositionActive, !hasMarkedText(),
              !(tableEditor.isActive && tableEditor.isComposing) else { return }
        if enabled {
            if tableEditor.isActive {
                if tableEditor.commitDraftForTransition(finishComposition: false) == .rejected {
                    return
                }
                let cellSourceLoc: Int
                if let storage = textStorage {
                    cellSourceLoc = tableEditor.activeCellSourceLocation(in: storage.mutableString)
                        ?? tableEditor.activeProjectedRange?.location ?? 0
                } else {
                    cellSourceLoc = tableEditor.activeProjectedRange?.location ?? 0
                }
                tableEditor.endSession(commit: false, moveCaretTo: cellSourceLoc, restoreFocus: true)
                window?.makeFirstResponder(self)
            }
            let savedSelection = selectedRange()
            let savedOffset = viewportOffsetForCharacter(at: savedSelection.location)
            let visibleAnchor = savedOffset == nil ? visibleViewportAnchor() : nil
            sourceMode = true
            sourceStyling?.setSourceMode(true)
            syncSourceModeTypographyAttributes()
            editingCoordinator?.enterSourceModeCleanup()
            clearVisualOverlaysForSourceMode()
            invalidateAllDisplayParagraphs()
            let loc = min(max(0, savedSelection.location), sourceUTF16Length)
            let len = min(max(0, savedSelection.length), max(0, sourceUTF16Length - loc))
            if let savedOffset {
                revealCharacter(at: loc, length: len, alignTop: false, viewportOffset: savedOffset)
            } else {
                setSelectedRange(NSRange(location: loc, length: len))
                if let visibleAnchor {
                    restoreViewportAnchor(location: visibleAnchor.location, offset: visibleAnchor.offset)
                }
            }
            if sourceStyling?.runs.isEmpty == true {
                editingCoordinator?.scheduleStyles(force: true)
            }
        } else {
            let savedSelection = selectedRange()
            let savedOffset = viewportOffsetForCharacter(at: savedSelection.location)
            let visibleAnchor = savedOffset == nil ? visibleViewportAnchor() : nil
            sourceMode = false
            sourceStyling?.setSourceMode(false)
            syncSourceModeTypographyAttributes()
            clearVisualOverlaysForSourceMode()
            updateActiveEditingLineRanges(invalidate: false)
            invalidateAllDisplayParagraphs()
            let loc = min(max(0, savedSelection.location), sourceUTF16Length)
            let len = min(max(0, savedSelection.length), max(0, sourceUTF16Length - loc))
            if let savedOffset {
                revealCharacter(at: loc, length: len, alignTop: false, viewportOffset: savedOffset)
                editingCoordinator?.exitSourceModeRefresh(
                    caret: NSRange(location: loc, length: len),
                    viewportOffset: savedOffset,
                    restoreSelection: true
                )
            } else {
                setSelectedRange(NSRange(location: loc, length: len))
                if let visibleAnchor {
                    restoreViewportAnchor(location: visibleAnchor.location, offset: visibleAnchor.offset)
                    editingCoordinator?.exitSourceModeRefresh(
                        caret: NSRange(location: visibleAnchor.location, length: 0),
                        viewportOffset: visibleAnchor.offset,
                        restoreSelection: false
                    )
                } else {
                    editingCoordinator?.exitSourceModeRefresh(
                        caret: NSRange(location: loc, length: len),
                        viewportOffset: nil,
                        restoreSelection: false
                    )
                }
            }
        }
    }

    private func clearVisualOverlaysForSourceMode() {
        for view in diagramViews.values { view.detach(); view.removeFromSuperview() }
        diagramViews.removeAll(keepingCapacity: true)
        for view in mediaViews { view.detach(); view.removeFromSuperview() }
        mediaViews.removeAll(keepingCapacity: true)
        mediaBlocks.removeAll(keepingCapacity: true)
        mediaProjection.removeAll(keepingCapacity: true)
        for view in mathViews { view.removeFromSuperview() }
        mathViews = []
        editingMathBlocks = []
        expandedMath = []
        for view in inlineMathViews { view.removeFromSuperview() }
        inlineMathViews = []
        inlineMath.removeAll(keepingCapacity: true)
        sortedInlineMathLocations = []
        inlineMathInvalidation = nil
        mathParagraphs.removeAll(keepingCapacity: true)
        clearFormulaTooltips()
        clearCodeCopyButtons()
        blocks = []
        expanded = []
        installedExpanded = []
        editingTypography = EditingTypography()
        collapsedTypography = []
        resetActiveEditingLineRanges()
        diagramStorage?.diagrams = []
        diagramStorage?.inlineMedia = []
        sourceStyling?.updateUnresolved([], in: self)
    }

    private func syncSourceModeTypographyAttributes() {
        let useMono = isPlainTextDocument || sourceMode
        font = useMono
            ? PlainTextStyling.font(size: bodyFontSize, codeFont: codeFontFamily)
            : AppFonts.bodyFont(family: bodyFontFamily, size: bodyFontSize)
        if let styling = sourceStyling {
            let base = isPlainTextDocument
                ? PlainTextStyling.baseAttributes(fontSize: bodyFontSize, codeFont: codeFontFamily)
                : styling.style(isMermaidDocument ? SourceStyleMask.codeBlock.rawValue : 0, sourceMode: sourceMode)
            sourceTypingAttributes = base
            defaultParagraphStyle = base[.paragraphStyle] as? NSParagraphStyle
            typingAttributes = base
        }
    }

    private func invalidateAllDisplayParagraphs() {
        guard let storage = textStorage, storage.length > 0, let diagramStorage else {
            needsLayout = true
            needsDisplay = true
            return
        }
        diagramStorage.performEditingTransaction {
            storage.edited(.editedAttributes, range: NSRange(location: 0, length: storage.length), changeInLength: 0)
        }
        reconfigureVisibleFragments()
        textLayoutManager?.invalidateLayout(for: diagramStorage.documentRange)
        needsLayout = true
        needsDisplay = true
        layoutSubtreeIfNeeded()
    }

    func clearCodeCopyButtons() {
        for button in codeCopyButtons.values {
            button.cancelFeedback()
            button.removeFromSuperview()
        }
        codeCopyButtons.removeAll(keepingCapacity: false)
    }

    func resetActiveEditingLineRanges() {
        activeEditingLineRanges = []
        livePreviewInvalidationCount = 0
        livePreviewInvalidatedCharacters = 0
        lastLivePreviewInvalidatedRanges = []
    }

    func isLineActiveForEditing(_ paragraphRange: NSRange) -> Bool {
        guard paragraphRange.length > 0 else { return true }
        if compositionActive {
            let marked = markedRange()
            if marked.location != NSNotFound {
                if marked.length == 0 {
                    if NSLocationInRange(marked.location, paragraphRange) { return true }
                } else if NSIntersectionRange(marked, paragraphRange).length > 0 {
                    return true
                }
            }
        }
        for active in activeEditingLineRanges {
            if active.length == 0 {
                if NSLocationInRange(active.location, paragraphRange) { return true }
            } else if NSIntersectionRange(active, paragraphRange).length > 0 {
                return true
            }
        }
        if !expandedMath.isEmpty {
            for block in editingMathBlocks where expandedMath.contains(block.item.identity) {
                if NSIntersectionRange(block.paragraphRange, paragraphRange).length > 0 {
                    return true
                }
            }
        }
        return false
    }

    func shouldUseLivePreview(for paragraphRange: NSRange) -> Bool {
        guard isLivePreviewDocument else { return false }
        return !isLineActiveForEditing(paragraphRange)
    }

    func updateActiveEditingLineRanges(invalidate: Bool) {
        guard !updatingActiveLines else { return }
        if invalidate && compositionActive { return }
        guard isLivePreviewDocument, let storage = textStorage, storage.length > 0 else {
            activeEditingLineRanges = []
            return
        }
        let next = LivePreviewProjection.activeLineRanges(
            in: storage.mutableString,
            selections: selectedRanges.map(\.rangeValue),
            markedRange: compositionActive ? markedRange() : NSRange(location: NSNotFound, length: 0)
        )
        guard next != activeEditingLineRanges else { return }
        let diff = LivePreviewProjection.symmetricDifference(
            old: activeEditingLineRanges,
            new: next,
            limit: storage.length
        )
        activeEditingLineRanges = next
        guard invalidate, !diff.isEmpty, let diagramStorage else { return }
        let start = ProcessInfo.processInfo.systemUptime
        updatingActiveLines = true
        defer { updatingActiveLines = false }
        diagramStorage.performEditingTransaction {
            for range in diff where range.length > 0 && NSMaxRange(range) <= storage.length {
                storage.edited(.editedAttributes, range: range, changeInLength: 0)
            }
        }
        // 对因选区移出而失效的屏外活动行（如文档顶部的 H1 标题）立即补齐单行布局，
        // 避免 TextKit 2 用默认估算行高替换真实高度导致文档总高瞬间跳动。
        if let manager = textLayoutManager, let content = manager.textContentManager {
            for range in diff where range.length > 0 && NSMaxRange(range) <= storage.length {
                if let startLoc = content.location(content.documentRange.location, offsetBy: range.location),
                   let endLoc = content.location(content.documentRange.location, offsetBy: NSMaxRange(range)),
                   let textRange = NSTextRange(location: startLoc, end: endLoc) {
                    manager.ensureLayout(for: textRange)
                }
            }
        }
        livePreviewInvalidationCount += 1
        lastLivePreviewInvalidatedRanges = diff
        livePreviewInvalidatedCharacters += diff.reduce(0) { $0 + $1.length }
        needsLayout = true
        needsDisplay = true
        #if DEBUG
        recordMainWork(since: start)
        #endif
    }
    #if DEBUG
    var findPanelActionCount = 0
    var findBarMonitor: FindBarMonitor?
    var lastCancelledFindBarMonitor: FindBarMonitor?
    var lastFinishedFindBarMonitor: FindBarMonitor?
    var findBarMonitorSerial = 0
    var maximumMainWorkMilliseconds = 0.0
    var installMilliseconds = 0.0
    var installPhases: [String: Double] = [:]
    var layoutPhases: [String: Double] = [:]
    func recordMainWork(since start: Double) {
        maximumMainWorkMilliseconds = max(maximumMainWorkMilliseconds, (ProcessInfo.processInfo.systemUptime - start) * 1000)
    }
    #endif
    private var placing = false

    override func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        guard isEditable else { return }
        if replacementRange.location != NSNotFound, !compositionActive {
            updateTypographyProjection(invalidate: true, editing: replacementRange)
        }
        settingMarked = true
        onCompositionState?(true)
        super.setMarkedText(string, selectedRange: selectedRange, replacementRange: replacementRange)
        settingMarked = false
        // 空字符串收尾不会经过 insertText/unmarkText；原生组合已结束时同步文档状态，
        // 否则 marked 会一直阻止自动保存、⌘S 与视图切换。
        if !hasMarkedText() { onCompositionState?(false); onCommit?() }
        UndoMenuState.scheduleRefresh()
    }
    override func deleteBackward(_ sender: Any?) {
        guard isEditable else { return }
        if shouldBlockCodeFenceBoundaryDelete(backward: true) { return }
        super.deleteBackward(sender)
        invalidateEnclosingCodeBlockSyntaxIfNeeded()
    }

    override func deleteBackwardByDecomposingPreviousCharacter(_ sender: Any?) {
        guard isEditable else { return }
        if shouldBlockCodeFenceBoundaryDelete(backward: true) { return }
        super.deleteBackwardByDecomposingPreviousCharacter(sender)
        invalidateEnclosingCodeBlockSyntaxIfNeeded()
    }

    override func deleteWordBackward(_ sender: Any?) {
        guard isEditable else { return }
        if shouldBlockCodeFenceBoundaryDelete(backward: true) { return }
        super.deleteWordBackward(sender)
        invalidateEnclosingCodeBlockSyntaxIfNeeded()
    }

    override func deleteForward(_ sender: Any?) {
        guard isEditable else { return }
        if shouldBlockCodeFenceBoundaryDelete(backward: false) { return }
        super.deleteForward(sender)
        invalidateEnclosingCodeBlockSyntaxIfNeeded()
    }

    override func deleteWordForward(_ sender: Any?) {
        guard isEditable else { return }
        if shouldBlockCodeFenceBoundaryDelete(backward: false) { return }
        super.deleteWordForward(sender)
        invalidateEnclosingCodeBlockSyntaxIfNeeded()
    }

    private func shouldBlockCodeFenceBoundaryDelete(backward: Bool) -> Bool {
        guard !isReading, isLivePreviewDocument, !compositionActive, let storage = textStorage else { return false }
        let selection = selectedRange()
        guard selection.length == 0 else { return false }
        let text: NSString = storage.mutableString
        for block in collapsedTypography {
            guard let code = block.codeBlock else { continue }
            if backward {
                if selection.location == code.bodyRange.location { return true }
            } else {
                let bodyEnd = codeBodyEndOffset(for: code, in: text)
                if selection.location == bodyEnd || selection.location == code.closingLine.location {
                    return true
                }
            }
        }
        return false
    }

    private func invalidateEnclosingCodeBlockSyntaxIfNeeded() {
        guard !isReading, !compositionActive, let storage = textStorage, storage.length > 0,
              let diagramStorage, let code = enclosingCodeBlockBody(for: selectedRange()) else { return }
        let clamped = NSIntersectionRange(code.bodyRange, NSRange(location: 0, length: storage.length))
        guard clamped.length > 0 else { return }
        diagramStorage.performEditingTransaction {
            storage.edited(.editedAttributes, range: clamped, changeInLength: 0)
        }
        needsDisplay = true
    }

    private func tryExpandCodeFenceOnInsert(plain: String, replacementRange: NSRange) -> Bool {
        guard !isReading, isLivePreviewDocument, isEditable, !compositionActive, !hasMarkedText(),
              let storage = textStorage else { return false }
        let targetRange = replacementRange.location != NSNotFound ? replacementRange : selectedRange()
        guard targetRange.location >= 0, NSMaxRange(targetRange) <= storage.length else { return false }
        guard let block = collapsedTypography.first(where: { item in
            guard let code = item.codeBlock else { return false }
            return targetRange.location >= code.bodyRange.location && NSMaxRange(targetRange) <= code.closingLine.location
        }), let code = block.codeBlock else { return false }

        // 快路径：仅当插入文本包含当前围栏字符（` 或 ~）时才检查碰撞。
        guard plain.utf16.contains(code.fenceChar) else { return false }
        let fullText: NSString = storage.mutableString
        guard NSMaxRange(code.range) <= fullText.length else { return false }

        let oldBody = fullText.substring(with: code.bodyRange)
        let localReplace = NSRange(location: targetRange.location - code.bodyRange.location, length: targetRange.length)
        guard localReplace.location >= 0, NSMaxRange(localReplace) <= (oldBody as NSString).length else { return false }
        let newBody = (oldBody as NSString).replacingCharacters(in: localReplace, with: plain)
        let maxInnerRun = CodeSyntaxHighlighter.maxBodyFenceRun(in: newBody, fenceChar: code.fenceChar)
        guard maxInnerRun >= code.fenceCount else { return false }

        let targetFenceCount = maxInnerRun + 1
        let addCount = targetFenceCount - code.fenceCount
        guard addCount > 0, let scalar = UnicodeScalar(code.fenceChar) else { return false }
        let extra = String(repeating: Character(scalar), count: addCount)

        let oldOpen = fullText.substring(with: code.openingLine)
        let oldClose = fullText.substring(with: code.closingLine)
        let openIndentLen = oldOpen.prefix { $0 == " " }.count
        let closeIndentLen = oldClose.prefix { $0 == " " }.count
        let newOpen = String(oldOpen.prefix(openIndentLen)) + extra + String(oldOpen.dropFirst(openIndentLen))
        let newClose = String(oldClose.prefix(closeIndentLen)) + extra + String(oldClose.dropFirst(closeIndentLen))
        let expandedFullText = newOpen + newBody + newClose

        let newOpenRange = NSRange(location: code.openingLine.location, length: (newOpen as NSString).length)
        let newBodyRange = NSRange(location: NSMaxRange(newOpenRange), length: (newBody as NSString).length)
        let newCloseRange = NSRange(location: NSMaxRange(newBodyRange), length: (newClose as NSString).length)
        let newFullRange = NSUnionRange(newOpenRange, newCloseRange)
        let updatedCode = CodeBlockDescriptor(
            range: newFullRange,
            openingLine: newOpenRange,
            closingLine: newCloseRange,
            bodyRange: newBodyRange,
            language: code.language,
            fenceChar: code.fenceChar,
            fenceCount: targetFenceCount,
            isFenced: true,
            isTopLevel: true
        )
        let updatedBlock = EditingTypography.Block(
            range: newFullRange,
            hidden: [newOpenRange, newCloseRange],
            properties: nil,
            codeBlock: updatedCode
        )

        let newCaret = targetRange.location + addCount + (plain as NSString).length
        pendingExpandedCodeBlock = (oldRange: code.range, newBlock: updatedBlock)
        breakUndoCoalescing()
        super.insertText(expandedFullText, replacementRange: code.range)
        breakUndoCoalescing()
        pendingExpandedCodeBlock = nil

        sourceStyling?.replaceCodeBlock(matching: code.range, with: updatedCode)
        let clampedCaret = min(max(0, newCaret), sourceUTF16Length)
        setSelectedRange(NSRange(location: clampedCaret, length: 0))
        invalidateEnclosingCodeBlockSyntaxIfNeeded()
        if !hasMarkedText() { onCompositionState?(false); onCommit?() }
        UndoMenuState.scheduleRefresh()
        return true
    }

    override func insertText(_ string: Any, replacementRange: NSRange) {
        guard isEditable else { return }
        let plain = (string as? NSAttributedString)?.string ?? (string as? String)
        if let plain, tryExpandCodeFenceOnInsert(plain: plain, replacementRange: replacementRange) {
            return
        }
        super.insertText(plain ?? string, replacementRange: replacementRange)
        if let plain,
           plain.unicodeScalars.contains(where: { $0 == "/" || $0 == "*" || $0 == "\"" || $0 == "'" || $0 == "`" || $0 == "<" || $0 == "-" }) {
            invalidateEnclosingCodeBlockSyntaxIfNeeded()
        }
        if !hasMarkedText() { onCompositionState?(false); onCommit?() }
        UndoMenuState.scheduleRefresh()
    }
    override func unmarkText() {
        super.unmarkText()
        if !settingMarked { onCompositionState?(false); onCommit?() }
        UndoMenuState.scheduleRefresh()
    }
    func shiftBlocks(for range: NSRange, delta: Int) {
        shiftEditingTypography(for: range, delta: delta)
        let preservedActiveTable = !isReading && tableEditor.isActive
            ? tableEditor.handleTextShift(original: range, delta: delta, storage: textStorage?.mutableString ?? ("" as NSString))
            : nil
        var keptMedia: [NoteMedia] = []
        var keptViews: [MediaView] = []
        var preservedOldRange: NSRange?
        for (index, var item) in mediaBlocks.enumerated() {
            if let preserved = preservedActiveTable, mediaViews[index] === preserved.mediaView {
                preservedOldRange = item.range
                item.range = preserved.newMediaRange
                keptMedia.append(item); keptViews.append(mediaViews[index])
                continue
            }
            if range.location >= NSMaxRange(item.range) { }
            else if NSMaxRange(range) <= item.range.location { item.range.location += delta }
            else { mediaViews[index].detach(); mediaViews[index].removeFromSuperview(); continue }
            keptMedia.append(item); keptViews.append(mediaViews[index])
        }
        mediaBlocks = keptMedia; mediaViews = keptViews
        mediaProjection = mediaProjection.compactMap { item in
            if let preserved = preservedActiveTable, let old = preservedOldRange, item == old {
                return preserved.newMediaRange
            }
            if range.location >= NSMaxRange(item) { return item }
            if NSMaxRange(range) <= item.location { return NSRange(location: item.location + delta, length: item.length) }
            return nil
        }
        blocks = blocks.compactMap { block in
            var block = block
            if range.location >= NSMaxRange(block.range) { return block }
            if NSMaxRange(range) <= block.range.location { block.range.location += delta; block.tailStart += delta; return block }
            if compositionActive {
                block.range.length = max(0, block.range.length + delta)
                if range.location <= block.tailStart { block.tailStart += delta }
                return block
            }
            // 后台重扫前保留上次有效图；源码范围在本次编辑后已过期。
            block.range.length = max(0, block.range.length + delta)
            if range.location <= block.tailStart { block.tailStart = max(block.range.location, block.tailStart + delta) }
            block.prepared = block.prepared?.withoutSourceInteraction()
            if let prepared = block.prepared { diagramViews[block.ordinal]?.update(prepared) }
            return block.range.length > 0 ? block : nil
        }
        activeEditingLineRanges = LivePreviewProjection.shift(
            activeEditingLineRanges,
            for: range,
            delta: delta,
            limit: textStorage?.length ?? 0
        )
        let storageLength = textStorage?.length ?? 0
        if !isReading && !inlineMath.isEmpty {
            var keptInline: [Int: InlineMathAttachment] = [:]
            var removedInline = false
            for (_, attachment) in inlineMath {
                let item = attachment.item
                let itemStart = item.range.location
                let itemEnd = NSMaxRange(item.range)
                if range.location >= itemEnd {
                    keptInline[itemStart] = attachment
                } else if NSMaxRange(range) <= itemStart {
                    let newLocation = itemStart + delta
                    if newLocation >= 0 && newLocation + item.range.length <= storageLength {
                        let shiftedRange = NSRange(location: newLocation, length: item.range.length)
                        attachment.item = NoteMath(range: shiftedRange, prepared: item.prepared, offset: item.offset)
                        keptInline[newLocation] = attachment
                    } else {
                        removedInline = true
                    }
                } else {
                    removedInline = true
                }
            }
            inlineMath = keptInline
            sortedInlineMathLocations = keptInline.keys.sorted()
            if removedInline {
                let valid = Set(keptInline.values.map(ObjectIdentifier.init))
                inlineMathViews.removeAll { view in
                    if !valid.contains(ObjectIdentifier(view.attachment)) {
                        view.removeFromSuperview()
                        return true
                    }
                    return false
                }
            }
        }
        if !isReading && !editingMathBlocks.isEmpty {
            var keptBlocks: [EditingMathBlock] = []
            var keptViews: [MathBlockView] = []
            var keptIdentities = Set<MathIdentity>()
            let currentText: NSString? = textStorage?.mutableString
            for (index, block) in editingMathBlocks.enumerated() {
                guard index < mathViews.count else { break }
                let view = mathViews[index]
                let isExpanded = expandedMath.contains(block.item.identity)
                if range.location >= NSMaxRange(block.paragraphRange) {
                    keptBlocks.append(block)
                    keptViews.append(view)
                    keptIdentities.insert(block.item.identity)
                } else if NSMaxRange(range) <= block.paragraphRange.location {
                    let newSourceLoc = block.range.location + delta
                    let newParaLoc = block.paragraphRange.location + delta
                    let newTailStart = max(newParaLoc, block.tailStart + delta)
                    if newParaLoc >= 0 && newParaLoc + block.paragraphRange.length <= storageLength
                        && newSourceLoc >= 0 && newSourceLoc + block.range.length <= storageLength {
                        let shiftedSource = NSRange(location: newSourceLoc, length: block.range.length)
                        let shiftedPara = NSRange(location: newParaLoc, length: block.paragraphRange.length)
                        let shiftedItem = NoteMath(range: shiftedSource, prepared: block.item.prepared, offset: block.item.offset)
                        view.item = shiftedItem
                        keptBlocks.append(EditingMathBlock(
                            range: shiftedSource,
                            paragraphRange: shiftedPara,
                            tailStart: newTailStart,
                            item: shiftedItem,
                            visiblePrefix: block.visiblePrefix,
                            prefixWidth: block.prefixWidth,
                            isQuote: block.isQuote
                        ))
                        keptViews.append(view)
                        keptIdentities.insert(shiftedItem.identity)
                    } else {
                        view.removeFromSuperview()
                    }
                } else if isExpanded {
                    // 展开态编辑块级公式源码时保持下方实时预览锚定至防抖刷新，避免每键闪烁跳动。
                    let newSourceLen = max(0, block.range.length + delta)
                    let newParaLen = max(0, block.paragraphRange.length + delta)
                    if newSourceLen >= 2, newParaLen > 0,
                       block.range.location + newSourceLen <= storageLength,
                       block.paragraphRange.location + newParaLen <= storageLength {
                        let shiftedSource = NSRange(location: block.range.location, length: newSourceLen)
                        let shiftedPara = currentText?.paragraphRange(for: shiftedSource)
                            ?? NSRange(location: block.paragraphRange.location, length: newParaLen)
                        let lastChar = max(shiftedSource.location, NSMaxRange(shiftedSource) - 1)
                        let shiftedTail = currentText?.paragraphRange(for: NSRange(location: lastChar, length: 0)).location
                            ?? shiftedPara.location
                        let shiftedItem = NoteMath(range: shiftedSource, prepared: block.item.prepared, offset: block.item.offset)
                        view.item = shiftedItem
                        keptBlocks.append(EditingMathBlock(
                            range: shiftedSource,
                            paragraphRange: shiftedPara,
                            tailStart: shiftedTail,
                            item: shiftedItem,
                            visiblePrefix: block.visiblePrefix,
                            prefixWidth: block.prefixWidth,
                            isQuote: block.isQuote
                        ))
                        keptViews.append(view)
                        keptIdentities.insert(shiftedItem.identity)
                    } else {
                        view.removeFromSuperview()
                    }
                } else {
                    // 非活动折叠块被编辑范围相交时立即从投影移出，待后台重扫重建。
                    view.removeFromSuperview()
                }
            }
            editingMathBlocks = keptBlocks
            mathViews = keptViews
            expandedMath = expandedMath.intersection(keptIdentities)
            rebuildEditingMathParagraphs()
        }
        // 组合时仅平移已有投影的范围，不改变展开状态、场景或组合区属性。
        updateProjectionRanges()
    }

    override func setFrameSize(_ newSize: NSSize) {
        let stableWidth = hostScroll?.stableContentWidth ?? newSize.width
        let changed = abs(stableWidth - lastStableContentWidth) > 0.25
        #if DEBUG && HORTUS_DEBUG_INSPECTION
        let frameChanged = abs(frame.width - newSize.width) > 0.25
        #endif
        super.setFrameSize(newSize)
        updateColumnInset(availableWidth: stableWidth)
        #if DEBUG && HORTUS_DEBUG_INSPECTION
        if frameChanged {
            DiagramInspection.recordScrollStability(event: "frame_width", view: self,
                                                     details: ["new_width": newSize.width,
                                                               "new_height": newSize.height])
        }
        #endif
        if changed {
            lastStableContentWidth = stableWidth
            #if DEBUG && HORTUS_DEBUG_INSPECTION
            DiagramInspection.recordScrollStability(event: "stable_width", view: self,
                                                     details: ["stable_width": stableWidth])
            #endif
            onWidthOrThemeChange?()
        }
    }
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        if !compositionActive, let storage = textStorage, storage.length > 0 {
            diagramStorage?.performEditingTransaction {
                storage.beginEditing()
                storage.edited(.editedAttributes, range: NSRange(location: 0, length: storage.length), changeInLength: 0)
                storage.endEditing()
            }
            if let manager = textLayoutManager, let content = manager.textContentManager {
                manager.invalidateLayout(for: content.documentRange)
            }
            needsLayout = true
            needsDisplay = true
        }
        onWidthOrThemeChange?()
    }
    func install(_ blocks: [NoteDiagram]) {
        #if DEBUG
        let started = ProcessInfo.processInfo.systemUptime
        defer { installMilliseconds = (ProcessInfo.processInfo.systemUptime - started) * 1000; recordMainWork(since: started) }
        #endif
        guard !compositionActive else { return }
        lastInstallRestoredDiagramViewport = false
        // 提交时重新取屏幕锚点，避免后台请求期间的主动滚动被旧坐标拉回。
        diagramViewportAnchor = self.blocks.lazy.compactMap { old in
            guard let next = blocks.first(where: { $0.ordinal == old.ordinal && $0.documentIdentity == old.documentIdentity && $0.sourceStart == old.sourceStart }),
                  next.previous != nil, let view = self.diagramViews[old.ordinal], !view.isHidden,
                  let anchor = view.viewportAnchors().first(where: { anchor in
                      next.prepared?.scene.hitRegions.contains(where: { $0.nodeId == anchor.nodeId }) == true
                  }) else { return nil }
            return (old.ordinal, anchor.nodeId, anchor.screenCenter)
        }.first
        let nextProjection: [NSRange] = isReading ? []
            : blocks.filter { $0.prepared != nil && !expanded.contains($0.ordinal) }.map(\.range)
                + projectedMediaParagraphs
                + projectedMathParagraphs
                + collapsedTypography.flatMap(\.hidden)
        let projectionChanged = diagramStorage?.diagrams != nextProjection
        let geometryChanged = projectionChanged || installedExpanded != expanded || self.blocks.count != blocks.count || zip(self.blocks, blocks).contains { old, new in
            old.range != new.range || old.prepared?.scene.height != new.prepared?.scene.height || old.reason != new.reason
        }
        let onlyTailHeightChanged = !projectionChanged && installedExpanded == expanded && expanded.isEmpty && self.blocks.count == blocks.count
            && blocks.last.map { $0.prepared != nil && NSMaxRange($0.range) == sourceUTF16Length } == true
            && zip(self.blocks.dropLast(), blocks.dropLast()).allSatisfy { $0.prepared?.scene.height == $1.prepared?.scene.height && $0.reason == $1.reason }
        // 源码投影未变时，只让尺寸变化的图及其后文失效，保留前文的原生布局。
        let invalidationStart: Int? = !projectionChanged && installedExpanded == expanded && self.blocks.count == blocks.count
            ? zip(self.blocks, blocks).first(where: { old, new in
                old.range != new.range || old.prepared?.scene.height != new.prepared?.scene.height || old.reason != new.reason
            }).map { min($0.0.range.location, $0.1.range.location) } : nil
        self.blocks = blocks
        installedExpanded = expanded
        diagramStorage?.diagrams = nextProjection
        let valid = Set(blocks.filter { $0.prepared != nil }.map(\.ordinal))
        for ordinal in Array(diagramViews.keys) where !valid.contains(ordinal) {
            diagramViews.removeValue(forKey: ordinal)?.detach()
        }
        for block in blocks {
            guard let prepared = block.prepared else { continue }
            if let view = diagramViews[block.ordinal] { view.update(prepared) }
            else {
                let view = DiagramView(prepared: prepared)
                view.isHidden = true
                view.onToggle = { [weak self] id in self?.onToggle?(block.ordinal, id) }
                if !isEmbedded {
                    view.onEditSource = { [weak self] in self?.onEditSource?(block.ordinal) }
                    view.onSourceRange = { [weak self] range in self?.onSourceRange?(block.ordinal, range) }
                    view.onFocus = { [weak self] in self?.onFocus?(block.ordinal) }
                    if isReading {
                        view.onReadingDoubleClick = { [weak self] in self?.onReadingDiagramDoubleClick?(block.ordinal) }
                    }
                } else if isReading {
                    view.onReadingDoubleClick = { [weak self] in self?.onEmbeddedDoubleClick?() }
                }
                view.onOpenLink = { [weak self] target, heading in
                    self?.onOpenLink?(block.ordinal, target, heading)
                }
                view.exportRequestProvider = { [weak self] in
                    self?.exportRequestProvider?(block.ordinal)
                }
                view.refreshHoverButtons()
                diagramViews[block.ordinal] = view
                addSubview(view)
            }
        }
        #if DEBUG
        let updated = ProcessInfo.processInfo.systemUptime
        #endif
        if isReading && blocks.isEmpty && diagramViews.isEmpty {
            // 阅读内容的样式、媒体和公式统一装好后再排首屏。
            needsLayout = true
            return
        }
        if !geometryChanged || onlyTailHeightChanged {
            if let manager = textLayoutManager, let content = manager.textContentManager {
                enumerateVisibleFragments { fragment in
                    if let fragment = fragment as? NoteLayoutFragment {
                        self.configure(fragment, at: content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location))
                    }
                }
            }
            for view in diagramViews.values { view.setFrameSize(CGSize(width: view.prepared.scene.width, height: view.prepared.scene.height)) }
            resizeDocument()
            restoreDiagramViewport()
            #if DEBUG
            installPhases = ["update_ms": (ProcessInfo.processInfo.systemUptime - started) * 1000]
            #endif
            needsDisplay = true
            return
        }
        guard let manager = textLayoutManager, let content = manager.textContentManager else { return }
        if projectionChanged, let storage = (content as? NSTextContentStorage)?.textStorage, storage.length > 0 {
            // 仅在源码/图之间切换时重建元素，宽度变化复用既有片段。
            content.performEditingTransaction {
                storage.edited(.editedAttributes, range: NSRange(location: 0, length: storage.length), changeInLength: 0)
            }
        }
        enumerateVisibleFragments { fragment in
            if let fragment = fragment as? NoteLayoutFragment {
                self.configure(fragment, at: content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location))
            }
        }
        #if DEBUG
        let enumerated = ProcessInfo.processInfo.systemUptime
        #endif
        if let invalidationStart, let start = content.location(content.documentRange.location, offsetBy: invalidationStart),
           let range = NSTextRange(location: start, end: content.documentRange.endLocation) {
            manager.invalidateLayout(for: range)
        } else { manager.invalidateLayout(for: content.documentRange) }
        #if DEBUG
        let invalidated = ProcessInfo.processInfo.systemUptime
        #endif
        needsLayout = true
        needsDisplay = true
        layoutSubtreeIfNeeded()
        #if DEBUG
        installPhases = ["update_ms": (updated - started) * 1000,
                         "enumerate_ms": (enumerated - updated) * 1000,
                         "invalidate_ms": (invalidated - enumerated) * 1000,
                         "layout_ms": (ProcessInfo.processInfo.systemUptime - invalidated) * 1000]
        #endif
    }
    private func restoreDiagramViewport() {
        guard let anchor = diagramViewportAnchor else { return }
        diagramViewportAnchor = nil
        guard !isEmbedded, let diagram = diagramViews[anchor.ordinal], !diagram.isHidden, let window,
              let scroll = enclosingScrollView,
              let hit = diagram.prepared.scene.hitRegions.first(where: { $0.nodeId == anchor.nodeID }) else { return }
        let current = diagram.convert(CGPoint(x: hit.rect.cgRect.midX, y: hit.rect.cgRect.midY), to: self)
        let target = convert(window.convertPoint(fromScreen: CGPoint(x: anchor.screen.x, y: anchor.screen.y)), from: nil)
        let clip = scroll.contentView
        var origin = clip.bounds.origin
        origin.y += current.y - target.y
        origin.y = min(maxScrollY, max(minScrollY, origin.y))
        guard abs(origin.y - clip.bounds.origin.y) > 0.25 else { return }
        clip.scroll(to: origin)
        scroll.reflectScrolledClipView(clip)
        lastInstallRestoredDiagramViewport = true
    }
    func configure(_ fragment: NoteLayoutFragment, at offset: Int) {
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        fragment.replacement = nil
        fragment.replacementPrefix = nil
        fragment.previewHeight = 0
        fragment.reason = nil
        fragment.propertiesLine = nil
        fragment.propertiesSummary = nil
        fragment.isDark = dark
        fragment.bodyFontSize = bodyFontSize
        fragment.bodyFontFamily = bodyFontFamily
        fragment.codeFontFamily = codeFontFamily
        fragment.calloutCardStyle = false
        fragment.calloutKind = .note
        fragment.calloutShowsIcon = false
        fragment.calloutTopGap = 0
        fragment.calloutVerticalPadding = 0
        fragment.hasInlinePills = false
        fragment.hasVectorCheckbox = false
        fragment.codeBlockHead = false
        fragment.codeBlockTail = false
        fragment.codeBlockCardStyle = false
        fragment.flushCodeBlockCards = flushCodeBlockCards
        fragment.codeBlockLanguage = nil
        fragment.codeBlockHeaderHeight = 0
        fragment.codeBlockTopGap = 0
        fragment.codeBlockIsDark = dark
        fragment.blockPadding = 0
        fragment.quoteHead = true
        fragment.quoteTail = true
        fragment.noticeWidth = layoutContentWidth
        fragment.enhancedContrast = increasedContrast
        let resolvedBodyFont = AppFonts.bodyFont(family: bodyFontFamily, size: bodyFontSize)
        let lineFont = sourceTypingAttributes?[.font] as? NSFont ?? font ?? resolvedBodyFont
        let extraSpacing: CGFloat = (isPlainTextDocument || sourceMode)
            ? PlainTextStyling.paragraphStyle(fontSize: bodyFontSize).lineSpacing
            : MacTypography.bodyLineSpacing(fontSize: Double(lineFont.pointSize))
        fragment.extraLineHeight = ceil(lineFont.ascender - lineFont.descender + lineFont.leading) + extraSpacing
        fragment.sourceMask = 0
        fragment.headingLevel = 0
        fragment.quoteTextIndent = MacTypography.quoteIndent(fontSize: bodyFontSize)
        if sourceMode {
            return
        }
        let typographyBlock = collapsedTypographyBlock(at: offset)
        if let storage = textStorage, offset < storage.length {
            let properties: String?
            if let fields = typographyBlock?.properties, offset == typographyBlock?.range.location {
                properties = EditingTypography.properties(fields)
            } else if isReading, offset == 0, (sourceStyling?.mask(at: offset) ?? 0) & 16384 != 0 {
                let line = storage.mutableString.lineRange(for: NSRange(location: 0, length: 0))
                properties = storage.mutableString.substring(with: line).trimmingCharacters(in: .newlines)
            } else {
                properties = nil
            }
            if let properties {
                let paragraph = NSMutableParagraphStyle()
                paragraph.lineBreakMode = .byTruncatingTail
                fragment.propertiesLine = NSAttributedString(string: properties,
                    attributes: [.font: resolvedBodyFont, .foregroundColor: NSColor.secondaryLabelColor, .paragraphStyle: paragraph])
                fragment.propertiesSummary = FrontmatterSummary.parse(properties)
                fragment.replacement = CGSize(width: layoutContentWidth, height: MacTypography.propertiesLineHeight(fontSize: bodyFontSize, bodyFont: bodyFontFamily))
                return
            }
        }
        if typographyBlock?.hidden.contains(where: { NSLocationInRange(offset, $0) }) == true {
            fragment.replacement = .zero
            return
        }
        let media = mediaIndices(at: offset)
        if let index = media.first, index < mediaViews.count {
            if mediaReplacesParagraph(mediaBlocks[index].range) {
                fragment.replacement = mediaViews[index].preferredSize
                return
            }
            fragment.previewHeight = media.reduce(0) { $0 + mediaViews[$1].preferredSize.height }
        }
        if let storage = textStorage, offset < storage.length, let styling = sourceStyling {
            fragment.sourceMask = styling.mask(at: offset)
            fragment.headingLevel = SourceStyleMask(rawValue: fragment.sourceMask).headingLevel
            let line = storage.mutableString.lineRange(for: NSRange(location: offset, length: 0))
            let blockStyleBits: SourceStyleMask = [.codeBlock, .quote, .callout, .rule]
            let pillBits: SourceStyleMask = [.inlineCode, .tag, .highlight]
            let isMmd = isMermaidDocument
            let isPlainText = isPlainTextDocument
            let liveOrReading = !isMmd && !isPlainText && !sourceMode && (isReading || shouldUseLivePreview(for: line))
            styling.overlapping(line) { run, _ in
                fragment.sourceMask |= run.mask & blockStyleBits.rawValue
                let m = SourceStyleMask(rawValue: run.mask)
                let level = m.headingLevel
                if level > 0 && fragment.headingLevel == 0 { fragment.headingLevel = level }
                if liveOrReading && !m.containsAny([.codeBlock, .fencedCode, .marker]) && m.containsAny(pillBits) {
                    fragment.hasInlinePills = true
                }
            }
            if liveOrReading {
                let rawLine = storage.mutableString.substring(with: line)
                if rawLine.contains("\u{2610}") || rawLine.contains("\u{2611}") {
                    fragment.hasVectorCheckbox = true
                } else if !isReading, rawLine.contains("[ ]") || rawLine.contains("[x]") || rawLine.contains("[X]") {
                    fragment.hasVectorCheckbox = true
                }
            }
            if SourceStyleMask(rawValue: fragment.sourceMask).contains(.codeBlock) { fragment.headingLevel = 0 }
            let emptyQuoteProbe: SourceStyleMask = [.marker, .quote, .codeBlock]
            if SourceStyleMask(rawValue: fragment.sourceMask).intersection(emptyQuoteProbe) == .marker {
                let raw = storage.mutableString.substring(with: line)
                if MacTextUtilities.isEmptyQuoteLine(raw) { fragment.sourceMask |= SourceStyleMask.quote.rawValue }
            }
        }
        if SourceStyleMask(rawValue: fragment.sourceMask).containsAny([.codeBlock, .quote, .callout]),
           let storage = textStorage, let styling = sourceStyling {
            let line = storage.mutableString.lineRange(for: NSRange(location: offset, length: 0))
            let emptyQuoteProbe: SourceStyleMask = [.marker, .quote, .codeBlock]
            func adjacentMask(at position: Int) -> SourceStyleMask {
                guard position >= 0, position < storage.length else { return [] }
                let range = storage.mutableString.lineRange(for: NSRange(location: position, length: 0))
                var mask = SourceStyleMask()
                styling.overlapping(range) { run, _ in mask.formUnion(SourceStyleMask(rawValue: run.mask)) }
                if mask.intersection(emptyQuoteProbe) == .marker {
                    let raw = storage.mutableString.substring(with: range)
                    if MacTextUtilities.isEmptyQuoteLine(raw) { mask.insert(.quote) }
                }
                return mask
            }
            let fragmentMask = SourceStyleMask(rawValue: fragment.sourceMask)
            if fragmentMask.contains(.codeBlock) {
                fragment.codeBlockIsDark = dark
                let previous = line.location - 1
                let next = NSMaxRange(line)
                let codeDescriptor: CodeBlockDescriptor?
                if isReading {
                    codeDescriptor = styling.codeBlock(containing: offset) ?? styling.codeBlock(overlapping: line)
                } else if isLivePreviewDocument {
                    codeDescriptor = typographyBlock?.codeBlock
                } else {
                    codeDescriptor = nil
                }
                if let codeDescriptor, codeDescriptor.isFenced && (isReading || codeDescriptor.isTopLevel) {
                    fragment.codeBlockCardStyle = true
                    fragment.codeBlockLanguage = codeDescriptor.language
                    fragment.codeBlockHeaderHeight = MacTypography.codeBlockHeaderHeight(fontSize: bodyFontSize)
                    fragment.blockPadding = MacTypography.codeBlockCardPadding(fontSize: bodyFontSize)
                    fragment.codeBlockHead = line.location <= codeDescriptor.bodyRange.location
                        && NSMaxRange(line) > codeDescriptor.bodyRange.location
                    fragment.codeBlockTail = NSMaxRange(line) >= NSMaxRange(codeDescriptor.bodyRange)
                    if fragment.codeBlockHead {
                        if isReading {
                            if previous >= 0 {
                                let prevLine = storage.mutableString.lineRange(for: NSRange(location: previous, length: 0))
                                let prevDescriptor = styling.codeBlock(containing: previous)
                                    ?? styling.codeBlock(overlapping: prevLine)
                                if let prevDescriptor, prevDescriptor.isFenced,
                                   prevDescriptor.bodyRange != codeDescriptor.bodyRange {
                                    fragment.codeBlockTopGap = MacTypography.codeBlockAdjacentGap(fontSize: bodyFontSize)
                                }
                            }
                        } else if isLivePreviewDocument {
                            let beforeBlock = codeDescriptor.range.location - 1
                            if beforeBlock >= 0,
                               let prevCollapsed = collapsedTypographyBlock(at: beforeBlock)?.codeBlock,
                               prevCollapsed.isFenced,
                               prevCollapsed.bodyRange != codeDescriptor.bodyRange {
                                fragment.codeBlockTopGap = MacTypography.codeBlockAdjacentGap(fontSize: bodyFontSize)
                            }
                        }
                    }
                } else {
                    fragment.blockPadding = MacTypography.codeBlockPadding(fontSize: bodyFontSize)
                    fragment.codeBlockHead = typographyBlock?.hidden.contains { NSLocationInRange(previous, $0) } == true
                        || !adjacentMask(at: previous).contains(.codeBlock)
                    fragment.codeBlockTail = typographyBlock?.hidden.contains { NSLocationInRange(next, $0) } == true
                        || !adjacentMask(at: next).contains(.codeBlock)
                }
            }
            if fragmentMask.containsAny(.quoteOrCallout) {
                let end = collapsedEditingMathBlock(at: offset).map { NSMaxRange($0.paragraphRange) } ?? NSMaxRange(line)
                let currentCallout = styling.calloutDescriptor(at: offset) ?? styling.calloutDescriptor(overlapping: line)
                if let currentCallout {
                    fragment.sourceMask |= SourceStyleMask.callout.rawValue
                    let prevCallout = line.location > 0 ? styling.calloutDescriptor(at: line.location - 1) : nil
                    let nextCallout = end < storage.length ? styling.calloutDescriptor(at: end) : nil
                    fragment.quoteHead = (prevCallout?.range != currentCallout.range)
                    fragment.quoteTail = (nextCallout?.range != currentCallout.range)
                    if !sourceMode {
                        fragment.calloutCardStyle = true
                        fragment.calloutKind = currentCallout.kind
                        fragment.calloutVerticalPadding = CalloutTheme.cardVerticalPadding(fontSize: bodyFontSize)
                        let isTitleLine = NSIntersectionRange(line, currentCallout.titleLine).length > 0
                        fragment.calloutShowsIcon = isTitleLine && (isReading || shouldUseLivePreview(for: line))
                        if fragment.quoteHead, let prevCallout, prevCallout.range != currentCallout.range {
                            fragment.calloutTopGap = 6
                        }
                    }
                } else {
                    fragment.quoteHead = !adjacentMask(at: line.location - 1).containsAny(.quoteOrCallout)
                    fragment.quoteTail = !adjacentMask(at: end).containsAny(.quoteOrCallout)
                    // Rust 标记整段引用，Callout 语义只附着在标题行。
                    if !fragmentMask.contains(.callout), !fragment.quoteHead {
                        var start = line.location
                        while start > 0 {
                            let prior = start - 1
                            let mask = adjacentMask(at: prior)
                            if mask.contains(.callout) { fragment.sourceMask |= SourceStyleMask.callout.rawValue; break }
                            guard mask.contains(.quote) else { break }
                            start = storage.mutableString.lineRange(for: NSRange(location: prior, length: 0)).location
                        }
                    }
                    if !sourceMode && SourceStyleMask(rawValue: fragment.sourceMask).contains(.callout) {
                        fragment.calloutCardStyle = true
                        fragment.calloutKind = .note
                        fragment.calloutVerticalPadding = CalloutTheme.cardVerticalPadding(fontSize: bodyFontSize)
                    }
                }
            }
        }
        if let math = mathView(at: offset) {
            fragment.replacement = math.preferredSize
            if isReading {
                if let storage = textStorage, math.item.range.location > offset {
                    let prefix = storage.mutableString.substring(with: NSRange(location: offset, length: math.item.range.location - offset))
                    if !prefix.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        fragment.replacementPrefix = NSAttributedString(string: prefix,
                            attributes: [.font: resolvedBodyFont, .foregroundColor: NSColor.labelColor])
                    }
                }
            } else if let block = collapsedEditingMathBlock(at: offset), let prefix = block.visiblePrefix {
                fragment.replacementPrefix = NSAttributedString(string: prefix,
                    attributes: [.font: resolvedBodyFont, .foregroundColor: NSColor.labelColor])
            }
            return
        }
        if !isReading, editingMathBlocks.contains(where: {
            !expandedMath.contains($0.item.identity) && offset > $0.paragraphRange.location && offset < NSMaxRange($0.paragraphRange)
        }) {
            fragment.replacement = .zero
            return
        }
        if let expandedMathView = expandedEditingMathView(at: offset) {
            fragment.previewHeight = expandedMathView.preferredSize.height + 12
        }
        guard let block = blocks.first(where: { NSLocationInRange(offset, $0.range) }) else { return }
        let head = offset == block.range.location
        if let prepared = block.prepared {
            if expanded.contains(block.ordinal) {
                if offset == block.tailStart { fragment.previewHeight = prepared.scene.height + 12 }
            } else {
                fragment.replacement = head ? CGSize(width: prepared.scene.width, height: prepared.scene.height) : .zero
            }
        }
        if head { fragment.reason = block.reason }
    }
    private func resizeDocument() {
        // 末块图的 frame 尚为零时，usage 仍给出完整内容高度；不能因此把文档缩回视口高度。
        let usageHeight = (textLayoutManager?.usageBoundsForTextContainer.maxY ?? 0) + 2 * textContainerInset.height
        let contentHeight: CGFloat
        if let last = blocks.last, NSMaxRange(last.range) == sourceUTF16Length,
           let view = diagramViews[last.ordinal], view.frame.maxY > 0 {
            // 末块没有后续正文，只需更新图与滚动尺寸，无需重新排版所有原生段落。
            contentHeight = max(view.frame.maxY + textContainerInset.height, usageHeight)
        } else { contentHeight = usageHeight }
        let width = isEmbedded ? frame.width
            : (enclosingScrollView as? DiagramScrollView)?.stableContentWidth ?? frame.width
        #if DEBUG
        let height = max(isEmbedded ? 0 : enclosingScrollView?.contentView.bounds.height ?? 0, contentHeight,
                         minimumDocumentHeightForTesting)
        #else
        let height = max(isEmbedded ? 0 : enclosingScrollView?.contentView.bounds.height ?? 0, contentHeight)
        #endif
        #if DEBUG && HORTUS_DEBUG_INSPECTION
        if abs(frame.height - height) > 0.5 {
            DiagramInspection.recordScrollStability(event: "document_resize", view: self,
                                                     details: ["content_height": contentHeight,
                                                               "new_height": height])
        }
        #endif
        if abs(frame.width - width) > 0.5 || abs(frame.height - height) > 0.5 {
            setFrameSize(NSSize(width: width, height: height))
            if abs(frame.height - height) <= 0.5 { onDocumentHeightChange?() }
        }
    }
    func reconfigureVisibleFragments() {
        guard let manager = textLayoutManager, let content = manager.textContentManager else { return }
        enumerateVisibleFragments { fragment in
            if let fragment = fragment as? NoteLayoutFragment {
                self.configure(fragment, at: content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location))
            }
        }
    }

    private func enumerateVisibleFragments(_ body: (NSTextLayoutFragment) -> Void) {
        guard let manager = textLayoutManager, let content = manager.textContentManager else { return }
        let viewport = manager.textViewportLayoutController.viewportRange
        let start = viewport?.location ?? content.documentRange.location
        let end = viewport?.endLocation ?? content.location(start, offsetBy: min(4096, sourceUTF16Length)) ?? content.documentRange.endLocation
        // 无 ensuresLayout 也会创建所经段落的缓存。必须在视口末尾停止，防止每键平移整篇元素缓存。
        let visibleMaxY = visibleRect.maxY
        manager.enumerateTextLayoutFragments(from: start, options: inlineMath.isEmpty ? [] : [.ensuresLayout]) { fragment in
            let fragmentTop = fragment.layoutFragmentFrame.minY + self.textContainerInset.height
            if fragment.rangeInElement.location.compare(end) != .orderedAscending && fragmentTop >= visibleMaxY {
                return false
            }
            body(fragment)
            return true
        }
    }

    private func ensureFormulaAccessibility() {
        guard isReading, !accessibilityChildrenBuilt else { return }
        accessibilityChildrenBuilt = true
        formulaAccessibilityBuildCount += 1
        var next: [MathIdentity: FormulaAccessibilityElement] = [:]
        next.reserveCapacity(accessibleFormulas.count)
        var labels: [String: String] = [:]
        for item in accessibleFormulas {
            let previous = formulaAccessibility[item.identity]?.item
            let element = formulaAccessibility[item.identity] ?? FormulaAccessibilityElement(item, host: self)
            element.item = item
            if previous == nil || previous?.prepared.block.latex != item.prepared.block.latex
                || previous?.prepared.reason != item.prepared.reason {
                let latex = item.prepared.block.latex
                let label: String
                if item.prepared.reason == nil {
                    label = labels[latex] ?? formulaAccessibilityLabel(item.prepared)
                    labels[latex] = label
                } else { label = formulaAccessibilityLabel(item.prepared) }
                element.setAccessibilityLabel(label)
            }
            if previous == nil || previous?.prepared.reason != item.prepared.reason {
                element.setAccessibilityHelp(item.prepared.reason)
            }
            next[item.identity] = element
        }
        formulaAccessibility = next

        var tableNext: [TableMathIdentity: TableFormulaAccessibilityElement] = [:]
        var tableChildren: [(Int, Any)] = []
        for (mediaIndex, media) in mediaBlocks.enumerated() {
            guard mediaIndex < mediaViews.count, !media.prepared.block.columns.isEmpty else { continue }
            for (cellIndex, formulas) in media.prepared.math.enumerated() {
                let row = cellIndex / media.prepared.block.columns.count
                let column = cellIndex % media.prepared.block.columns.count
                for (formulaIndex, formula) in formulas.enumerated() {
                    let key = TableMathIdentity(block: media.prepared.block.blockId, cell: cellIndex, formula: formulaIndex)
                    let element: TableFormulaAccessibilityElement
                    if let existing = tableFormulaAccessibility[key] {
                        existing.update(media: mediaViews[mediaIndex], prepared: formula)
                        element = existing
                    } else {
                        element = TableFormulaAccessibilityElement(
                            host: self, media: mediaViews[mediaIndex], row: row, column: column,
                            formulaIndex: formulaIndex, prepared: formula)
                    }
                    tableNext[key] = element
                    tableChildren.append((media.range.location, element))
                }
            }
        }
        tableFormulaAccessibility = tableNext

        var ordered: [(Int, Any)] = accessibleFormulas.compactMap { item in
            formulaAccessibility[item.identity].map { (item.range.location, $0 as Any) }
        }
        ordered += blocks.compactMap { block in diagramViews[block.ordinal].map { (block.range.location, $0 as Any) } }
        ordered += zip(mediaBlocks, mediaViews).map { ($0.0.range.location, $0.1 as Any) }
        ordered += tableChildren
        let native = (super.accessibilityChildren() ?? []).filter {
            !($0 is InlineMathView) && !($0 is MathBlockView) && !($0 is DiagramView) && !($0 is MediaView)
        }
        readingAccessibilityChildren = native + ordered.sorted { $0.0 < $1.0 }.map { $0.1 }
    }

    func installFormulaAccessibility(_ items: [NoteMath]) {
        accessibleFormulas = items.sorted { $0.range.location < $1.range.location }
        accessibilityChildrenBuilt = false
        formulaAccessibilityBuildCount = 0
        if items.isEmpty {
            formulaAccessibility.removeAll(keepingCapacity: true)
            tableFormulaAccessibility.removeAll(keepingCapacity: true)
            readingAccessibilityChildren = []
        }
    }

    func clearFormulaAccessibility() {
        accessibleFormulas = []
        formulaAccessibility.removeAll(keepingCapacity: false)
        tableFormulaAccessibility.removeAll(keepingCapacity: false)
        readingAccessibilityChildren = []
        accessibilityChildrenBuilt = false
    }
    override func accessibilityChildren() -> [Any]? {
        guard isReading else { return super.accessibilityChildren() }
        ensureFormulaAccessibility()
        return readingAccessibilityChildren
    }
    override func accessibilityAttributedString(for range: NSRange) -> NSAttributedString? {
        guard isReading else { return super.accessibilityAttributedString(for: range) }
        guard let storage = textStorage, range.location != NSNotFound, range.location <= storage.length,
              range.length <= storage.length - range.location else { return nil }
        ensureFormulaAccessibility()
        let result = NSMutableAttributedString(attributedString:
            super.accessibilityAttributedString(for: range) ?? storage.attributedSubstring(from: range))
        for item in accessibleFormulas where NSIntersectionRange(item.range, range).length > 0 {
            guard let element = formulaAccessibility[item.identity] else { continue }
            let local = NSRange(location: item.range.location - range.location, length: item.range.length)
            guard local.location >= 0, NSMaxRange(local) <= result.length else { continue }
            result.addAttribute(.accessibilityAttachment, value: element, range: local)
        }
        return result
    }
    override func accessibilityString(for range: NSRange) -> String? {
        isReading ? accessibilityAttributedString(for: range)?.string : super.accessibilityString(for: range)
    }
    override func accessibilityFrame(for range: NSRange) -> NSRect {
        if isReading, let item = accessibleFormulas.first(where: { $0.range == range }) {
            return formulaAccessibilityFrame(item)
        }
        return super.accessibilityFrame(for: range)
    }
    override func accessibilityRange(for point: NSPoint) -> NSRange {
        if isReading, let item = accessibleFormulas.first(where: { formulaAccessibilityFrame($0).contains(point) }) {
            return item.range
        }
        return super.accessibilityRange(for: point)
    }
    override func accessibilityHitTest(_ point: NSPoint) -> Any? {
        let result: AccessibilityHitResult = MainActor.assumeIsolated {
            AccessibilityHitResult(value: accessibilityHitTestOnMainActor(point))
        }
        return result.value
    }
    @MainActor
    private func accessibilityHitTestOnMainActor(_ point: NSPoint) -> Any? {
        guard isReading else { return super.accessibilityHitTest(point) }
        return formulaAccessibilityElement(at: point) ?? super.accessibilityHitTest(point)
    }
    func formulaAccessibilityElement(at point: NSPoint) -> NSAccessibilityElement? {
        guard isReading else { return nil }
        ensureFormulaAccessibility()
        for item in accessibleFormulas {
            guard let element = formulaAccessibility[item.identity] else { continue }
            let frame = element.accessibilityFrame()
            if !frame.isEmpty && frame.contains(point) { return element }
        }
        for element in tableFormulaAccessibility.values {
            let frame = element.accessibilityFrame()
            if !frame.isEmpty && frame.contains(point) { return element }
        }
        return nil
    }
    func formulaAccessibilityFrame(_ item: NoteMath) -> NSRect {
        guard let window else { return .zero }
        // 已挂载公式的视图就是当前绘制和命中的实际几何；不要再从可能滞后的
        // TextKit fragment 副本推导 AX frame。
        if let attachment = inlineMath[item.range.location],
           let formula = inlineMathViews.first(where: { $0.attachment === attachment }),
           !formula.isHidden, formula.superview === self, !formula.frame.isEmpty,
           visibleRect.intersects(formula.frame) {
            return window.convertToScreen(formula.convert(formula.bounds, to: nil))
        }
        if let math = mathViews.first(where: { $0.item.identity == item.identity }),
           !math.isHidden, math.superview === self, !math.frame.isEmpty,
           visibleRect.intersects(math.frame) {
            let visible = math.frame.intersection(visibleRect)
            return window.convertToScreen(convert(visible, to: nil))
        }
        guard let manager = textLayoutManager, let content = manager.textContentManager,
              let location = content.location(content.documentRange.location, offsetBy: item.range.location),
              let fragment = manager.textLayoutFragment(for: location),
              fragment.state.rawValue >= NSTextLayoutFragment.State.layoutAvailable.rawValue else { return .zero }
        let fragmentRect = fragment.layoutFragmentFrame.offsetBy(dx: textContainerInset.width, dy: textContainerInset.height)
        guard visibleRect.intersects(fragmentRect) else { return .zero }
        var rect: CGRect
        if let attachment = inlineMath[item.range.location] {
            rect = fragment.frameForTextAttachment(at: location)
            guard !rect.isEmpty else { return .zero }
            rect.size = attachment.bounds.size
            let local = content.offset(from: fragment.rangeInElement.location, to: location)
            if let line = fragment.textLineFragments.first(where: { NSLocationInRange(local, $0.characterRange) }) {
                rect.origin.y = line.typographicBounds.minY + line.glyphOrigin.y - attachment.ascent
            }
            rect = rect.offsetBy(dx: fragment.layoutFragmentFrame.minX + textContainerInset.width,
                                 dy: fragment.layoutFragmentFrame.minY + textContainerInset.height)
        } else if let math = mathViews.first(where: { $0.item.identity == item.identity }) {
            rect = CGRect(origin: CGPoint(x: textContainerInset.width - 12, y: fragment.layoutFragmentFrame.minY + textContainerInset.height),
                          size: CGSize(width: math.frame.width, height: math.preferredSize.height))
        } else { return .zero }
        return window.convertToScreen(convert(rect, to: nil))
    }
    func clearFormulaTooltips() {
        for tag in formulaTooltips.keys { removeToolTip(tag) }; formulaTooltips = [:]
    }
    @objc func view(_ view: NSView, stringForToolTip tag: NSView.ToolTipTag, point: NSPoint, userData data: UnsafeMutableRawPointer?) -> String {
        formulaTooltips[tag] ?? ""
    }

    // MARK: 统一拆卸

    /// 仅清空附加内容：图、媒体、块级/行内公式、无障碍缓存与提示框。
    /// 保留 TextKit 存储、委托和通知观察者，供同一视图切换文档或复用；幂等。
    func clearAttachedContent() {
        tableEditor.tearDown()
        for view in diagramViews.values { view.detach(); view.removeFromSuperview() }
        diagramViews.removeAll(keepingCapacity: true)
        for view in mediaViews { view.detach(); view.removeFromSuperview() }
        mediaViews.removeAll(keepingCapacity: true)
        mediaBlocks.removeAll(keepingCapacity: true)
        mediaProjection.removeAll(keepingCapacity: true)
        for view in mathViews { view.removeFromSuperview() }
        mathViews = []
        editingMathBlocks = []
        expandedMath = []
        for view in inlineMathViews { view.removeFromSuperview() }
        inlineMathViews = []
        inlineMath.removeAll(keepingCapacity: true)
        sortedInlineMathLocations = []
        inlineMathInvalidation = nil
        clearFormulaAccessibility()
        clearFormulaTooltips()
        clearCodeCopyButtons()
        blocks = []
        expanded = []
        installedExpanded = []
        resetActiveEditingLineRanges()
        diagramViewportAnchor = nil
        diagramPending = false
        diagramIssue = nil
        diagramStorage?.diagrams = []
        diagramStorage?.inlineMedia = []
        readingFinder?.invalidate()
        cancelLineHighlight()
    }

    /// 彻底销毁前的收尾：清空附加内容，并解除存储、委托、回调、查找栏与通知观察者。
    /// 销毁后的视图不再复用；幂等，可重复调用。
    func tearDownForRemoval() {
        finishComposition()
        clearAttachedContent()
        #if DEBUG
        cancelFindBarMonitor()
        #endif
        undoManager?.removeAllActions()
        onWidthOrThemeChange = nil; onToggle = nil; onEditSource = nil; onSourceRange = nil
        onReadingDiagramDoubleClick = nil; onEmbeddedDoubleClick = nil; embeddedHitsInteractiveElement = nil
        onFocus = nil; onOpenLink = nil; exportRequestProvider = nil
        #if DEBUG
        onFreshRender = nil
        #endif
        onCompositionState = nil; onCommit = nil
        delegate = nil; textStorage?.delegate = nil
        editingCoordinator = nil; readingCoordinator = nil
        readingFinder?.finder.findBarContainer = nil
        readingFinder = nil
        string = ""
        textLayoutManager?.delegate = nil
        if let manager = textLayoutManager { manager.textContentManager?.removeTextLayoutManager(manager) }
        diagramStorage = nil
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        NotificationCenter.default.removeObserver(self)
    }

    /// 返回指定字符偏移所在围栏代码块卡片在视图坐标系下的完整矩形（与 `drawCodeBlockCard` / 复制按钮同源）。
    func codeBlockHeaderRect(at offset: Int, headerHeight: CGFloat) -> CGRect? {
        guard let manager = textLayoutManager, let content = manager.textContentManager,
              offset >= 0, offset <= sourceUTF16Length,
              let location = content.location(content.documentRange.location, offsetBy: offset) else { return nil }
        if let end = content.location(location, offsetBy: min(1, sourceUTF16Length - offset)),
           let range = NSTextRange(location: location, end: end) {
            manager.ensureLayout(for: range)
        }
        guard let fragment = manager.textLayoutFragment(for: location) as? NoteLayoutFragment else { return nil }
        let frame = fragment.layoutFragmentFrame
        guard frame.height > 0 else { return nil }
        let bounds = fragment.codeBlockCardHorizontalBounds()
        let topGap = fragment.codeBlockHead ? fragment.codeBlockTopGap : 0
        return CGRect(
            x: textContainerInset.width + bounds.minX,
            y: textContainerInset.height + frame.minY + topGap,
            width: max(0, bounds.maxX - bounds.minX),
            height: headerHeight
        )
    }

    override func layout() {
        #if DEBUG
        let started = ProcessInfo.processInfo.systemUptime
        defer { recordMainWork(since: started) }
        #endif
        super.layout()
        #if DEBUG
        let native = ProcessInfo.processInfo.systemUptime
        #endif
        guard !placing, let manager = textLayoutManager, let content = manager.textContentManager else { return }
        placing = true
        defer { placing = false }
        var visibleDiagrams = Set<UInt32>()
        var visibleMedia = Set<ObjectIdentifier>()
        var visibleMath = Set<ObjectIdentifier>()
        var visibleCodeCopyOffsets = Set<Int>()
        let oldInlineViews = inlineMathViews
        let retainedInline = Dictionary(oldInlineViews.map { (ObjectIdentifier($0.attachment), $0) }, uniquingKeysWith: { first, _ in first })
        var mounted = Set<ObjectIdentifier>()
        clearFormulaTooltips()
        inlineMathViews = []
        #if DEBUG
        let ensured = ProcessInfo.processInfo.systemUptime
        #endif
        // 由原生视口控制器排版可见内容，不为放置叠加视图强制排完整篇笔记。
        enumerateVisibleFragments { fragment in
            let offset = content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location)
            if let fragment = fragment as? NoteLayoutFragment {
                self.configure(fragment, at: offset)
                if fragment.codeBlockCardStyle && fragment.codeBlockHead && !self.sourceMode {
                    let descriptor: CodeBlockDescriptor?
                    if self.isReading {
                        let lineRange = (self.textStorage?.mutableString).map { storage in
                            storage.lineRange(for: NSRange(location: min(offset, max(0, storage.length)), length: 0))
                        }
                        descriptor = self.sourceStyling?.codeBlock(containing: offset)
                            ?? lineRange.flatMap { self.sourceStyling?.codeBlock(overlapping: $0) }
                    } else {
                        descriptor = self.collapsedTypographyBlock(at: offset)?.codeBlock
                    }
                    if let descriptor {
                        let key = descriptor.bodyRange.location
                        visibleCodeCopyOffsets.insert(key)
                        let button: CodeBlockCopyButton
                        if let existing = self.codeCopyButtons[key] {
                            button = existing
                        } else {
                            let created = CodeBlockCopyButton()
                            self.codeCopyButtons[key] = created
                            button = created
                        }
                        let bodyRange = descriptor.bodyRange
                        let isEmptyPlaceholder = descriptor.isEmptyPlaceholder
                        button.onCopy = { [weak self] in
                            guard let self else { return }
                            if isEmptyPlaceholder {
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString("", forType: .string)
                                return
                            }
                            guard let storage = self.textStorage,
                                  bodyRange.location >= 0, NSMaxRange(bodyRange) <= storage.length else { return }
                            let raw = storage.mutableString.substring(with: bodyRange)
                            let pure = CodeSyntaxHighlighter.copyableBody(from: raw)
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(pure, forType: .string)
                        }
                        let cardBounds = fragment.codeBlockCardHorizontalBounds()
                        let cardRight = self.textContainerInset.width + cardBounds.maxX
                        let headerTop = self.textContainerInset.height + fragment.layoutFragmentFrame.minY + fragment.codeBlockTopGap
                        let btnSize = CGSize(width: 24, height: 20)
                        button.frame = CGRect(
                            x: floor(cardRight - btnSize.width - 8),
                            y: floor(headerTop + (fragment.codeBlockHeaderHeight - btnSize.height) / 2),
                            width: btnSize.width,
                            height: btnSize.height
                        )
                        if button.superview !== self { self.addSubview(button) }
                        button.isHidden = false
                    }
                }
            }
            if let paragraph = fragment.textElement as? NSTextParagraph {
                paragraph.attributedString.enumerateAttribute(.attachment,
                    in: NSRange(location: 0, length: paragraph.attributedString.length)) { value, range, _ in
                    guard let attachment = value as? InlineMathAttachment,
                          let location = content.location(fragment.rangeInElement.location, offsetBy: range.location) else { return }
                    let absolute = offset + range.location
                    guard self.inlineMath[absolute] === attachment, attachment.item.range.location == absolute,
                          mounted.insert(ObjectIdentifier(attachment)).inserted else { return }
                    var rect = fragment.frameForTextAttachment(at: location)
                    rect.size = attachment.bounds.size
                    let local = content.offset(from: fragment.rangeInElement.location, to: location)
                    if let line = fragment.textLineFragments.first(where: { NSLocationInRange(local, $0.characterRange) }) {
                        // 原生附件矩形会取整；矢量盒子直接对齐文字行的精确基线。
                        rect.origin.y = line.typographicBounds.minY + line.glyphOrigin.y - attachment.ascent
                    }
                    let fragmentRect = fragment.layoutFragmentFrame.offsetBy(dx: self.textContainerInset.width,
                                                                             dy: self.textContainerInset.height)
                    rect = rect.offsetBy(dx: fragmentRect.minX, dy: fragmentRect.minY)
                    guard rect.intersects(self.visibleRect) || fragmentRect.intersects(self.visibleRect) else { return }
                    let formula = retainedInline[ObjectIdentifier(attachment)] ?? InlineMathView(attachment)
                    formula.frame = rect
                    if formula.superview !== self { self.addSubview(formula) }
                    formula.isHidden = false
                    self.inlineMathViews.append(formula)
                    if let reason = attachment.item.prepared.reason {
                        let tag = self.addToolTip(rect, owner: self, userData: nil)
                        self.formulaTooltips[tag] = reason
                    }
                }
            }
            if let math = self.mathView(at: offset) {
                visibleMath.insert(ObjectIdentifier(math))
                if let fragment = fragment as? NoteLayoutFragment {
                    let collapsedBlock = self.collapsedEditingMathBlock(at: offset)
                    let isQuote = SourceStyleMask(rawValue: fragment.sourceMask).containsAny(.quoteOrCallout)
                    let quote = self.isReading
                        ? isQuote
                        : (collapsedBlock?.isQuote ?? isQuote)
                    if math.containerPrefix != fragment.replacementPrefix || math.quote != quote
                        || math.quoteHead != fragment.quoteHead || math.quoteTail != fragment.quoteTail {
                        math.needsDisplay = true
                    }
                    math.containerPrefix = fragment.replacementPrefix
                    math.quote = quote
                    math.quoteHead = fragment.quoteHead; math.quoteTail = fragment.quoteTail
                }
                math.frame.origin = CGPoint(x: self.textContainerInset.width - 12, y: fragment.layoutFragmentFrame.minY + self.textContainerInset.height)
                math.isHidden = false
            } else if let math = self.expandedEditingMathView(at: offset) {
                visibleMath.insert(ObjectIdentifier(math))
                if math.containerPrefix != nil || math.quote {
                    math.containerPrefix = nil
                    math.quote = false
                    math.needsDisplay = true
                }
                let previewHeight = (fragment as? NoteLayoutFragment)?.previewHeight ?? 0
                let y = fragment.layoutFragmentFrame.maxY - previewHeight + 12
                math.frame.origin = CGPoint(x: self.textContainerInset.width - 12, y: y + self.textContainerInset.height)
                math.isHidden = false
            }
            let indices = self.mediaIndices(at: offset)
            var mediaY = fragment.layoutFragmentFrame.minY
            if let index = indices.first, !self.mediaReplacesParagraph(self.mediaBlocks[index].range) {
                mediaY = fragment.layoutFragmentFrame.maxY - indices.reduce(0) { $0 + self.mediaViews[$1].preferredSize.height }
            }
            for index in indices {
                let media = self.mediaViews[index]
                visibleMedia.insert(ObjectIdentifier(media))
                media.frame.origin = CGPoint(x: self.textContainerInset.width, y: mediaY + self.textContainerInset.height)
                media.isHidden = false; media.becameVisible()
                mediaY += media.preferredSize.height
            }
            if let block = self.blocks.first(where: { block in
                if !self.expanded.contains(block.ordinal) { return block.range.location == offset }
                return block.tailStart == offset
            }), let view = self.diagramViews[block.ordinal] {
                visibleDiagrams.insert(block.ordinal)
                let preview = self.expanded.contains(block.ordinal)
                let previewHeight = (fragment as? NoteLayoutFragment)?.previewHeight ?? 0
                let y = preview ? fragment.layoutFragmentFrame.maxY - previewHeight + 12 : fragment.layoutFragmentFrame.minY
                view.frame = CGRect(x: self.textContainerInset.width,
                                    y: y + self.textContainerInset.height,
                                    width: view.prepared.scene.width, height: view.prepared.scene.height)
                view.isHidden = false
            }
        }
        let enumerated = ProcessInfo.processInfo.systemUptime
        // 滚动时保留仍可见的媒体、图表和公式，避免先隐藏再显示触发重绘、布局抖动或滚动目标重置。
        for (ordinal, view) in diagramViews where !visibleDiagrams.contains(ordinal) { view.isHidden = true }
        for media in mediaViews where !visibleMedia.contains(ObjectIdentifier(media)) { media.isHidden = true }
        for math in mathViews where !visibleMath.contains(ObjectIdentifier(math)) { math.isHidden = true }
        for key in Array(codeCopyButtons.keys) where !visibleCodeCopyOffsets.contains(key) {
            codeCopyButtons.removeValue(forKey: key)?.removeFromSuperview()
        }
        oldInlineViews.filter { old in !inlineMathViews.contains { $0 === old } }.forEach { $0.removeFromSuperview() }
        if !isReading && tableEditor.isActive {
            tableEditor.repositionActionBar()
        }
        resizeDocument()
        restoreDiagramViewport()
        recordMediaDisplay()
        #if DEBUG
        layoutPhases = ["native_ms": (native - started) * 1000, "ensure_ms": (ensured - native) * 1000,
                        "enumerate_ms": (enumerated - ensured) * 1000,
                        "size_ms": (ProcessInfo.processInfo.systemUptime - enumerated) * 1000]
        #endif
    }
}
