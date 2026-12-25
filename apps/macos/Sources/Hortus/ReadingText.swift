import AppKit
import SwiftUI
import HortusCore
import HortusApple

private struct ReadingRefreshResult: Sendable {
    let model: ReadingViewModel
    let snapshot: DocumentSnapshot?
    let media: [PreparedMedia]
    var math: [PreparedMathBlock] = []
    var knowledge: KnowledgeMarkupInfo? = nil
    var phases: [String: Double]
}

struct ReadingText: NSViewRepresentable {
    var mathService = MathService.shared
    let document: NoteDocument
    let path, vault: String
    let fontSize: Double
    let service: DiagramService
    let core: WorkspaceCore?
    /// 阅读面点击图节点/边时进入编辑视图；由 Workspace 的统一切换队列处理。
    let openSource: (Int, Int) -> Void
    /// 阅读面全元素双击或图节点跳转进入编辑视图（携带实测视口偏移与结构化落点目标）。
    var openSourceEntry: ((Int, Int, CGFloat?, EditingEntryTarget) -> Void)? = nil
    let remember: (UInt32, [String]) -> Void
    var onFocus: ((UInt32) -> Void)? = nil
    var onActivate: (() -> Void)? = nil
    var refreshToken: Int = 0
    var knowledgeHandle: VaultHandle? = nil
    var knowledgeVersion = 0
    var openLink: ((String, String?) -> Void)? = nil
    var openResolvedLink: ((String, String?) -> Void)? = nil
    var openSourceLink: ((String) -> Void)? = nil
    var showTag: ((String) -> Void)? = nil
    var bodyFont: String? = nil
    var codeFont: String? = nil
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeNSView(context: Context) -> NSScrollView {
        let scroll = DiagramScrollView()
        scroll.drawsBackground = false; scroll.hasVerticalScroller = true; scroll.autohidesScrollers = true
        scroll.automaticallyAdjustsContentInsets = true
        scroll.contentView.postsBoundsChangedNotifications = true
        let view = DiagramTextView(diagramLayout: true)
        view.isReading = true; view.isEditable = false; view.isSelectable = true; view.isRichText = true
        view.drawsBackground = false; view.usesFindBar = true; view.allowsUndo = false
        view.isVerticallyResizable = true; view.isHorizontallyResizable = false
        view.textContainerInset = NSSize(width: 30, height: 24)
        view.textContainer?.lineFragmentPadding = 0; view.textContainer?.widthTracksTextView = true
        view.autoresizingMask = [.width]; scroll.documentView = view
        context.coordinator.view = view; view.readingCoordinator = context.coordinator
        return scroll
    }
    func updateNSView(_ scroll: NSScrollView, context: Context) { context.coordinator.update(self) }
    static func dismantleNSView(_ scroll: NSScrollView, coordinator: Coordinator) {
        coordinator.detach()
        (scroll.documentView as? DiagramTextView)?.tearDownForRemoval()
        scroll.documentView = nil
    }

    @MainActor final class Coordinator: NSObject, @preconcurrency NSTextLayoutManagerDelegate {
        private struct RefreshKey: Equatable {
            let revision: UInt64
            let width: Double
            let dark: Bool
            let increasedContrast: Bool
            let size: Double
            let bodyFont: String?
            let codeFont: String?
            let scrollerStyle: Int
            let forcedGeneration: UInt64
            let knowledgeVersion: Int
        }

        weak var view: DiagramTextView?
        var input: ReadingText?
        var model: ReadingViewModel?
        private var preparedMath: [PreparedMathBlock] = []
        var ranges: [NSRange] = []
        private var readingCodeSourceRanges: [ReadingCodeSourceRange] = []
        private var omittedOffsets: [Int: [Int]] = [:]
        private var insertedPlaceholders: [Int: [ReadingInjectedCodePlaceholder]] = [:]
        private var propertiesLabelDeltas: [Int] = []
        var task: Task<Void, Never>?
        private var debounceTask: Task<Void, Never>?
        private var scrollObserver: NSObjectProtocol?
        private var outlineScrollTask: Task<Void, Never>?
        let styling = SourceStyling()
        var pending = false
        var submittedRequests = 0
        var latencyMilliseconds = 0.0
        private var generation = 0
        private var inFlightToken: Int?
        private var inFlightKey: RefreshKey?
        private var refreshQueued = false
        private var forcedGeneration: UInt64 = 0
        private var width = 0.0
        private var dark = false
        private var increasedContrast = false
        private var size = 0.0
        private var bodyFont: String?
        private var codeFont: String?
        private var scrollerStyle: NSScroller.Style?
        private var source = "" {
            didSet { cachedSourceUTF16Length = (source as NSString).length }
        }
        private var cachedSourceUTF16Length = 0
        private var knowledge: KnowledgeMarkupInfo?
        private var installedKnowledgeVersion = 0
        private var pendingRevealLength = 0
        private var pendingRevealViewportOffset: CGFloat?
        private var fallbacks: [Bool] = []
        var displayedAt = 0.0
        var firstRefreshStartedAt = 0.0
        var changedCharacters = 0
        var phaseMilliseconds: [String: Double] = [:]
        private var rendered: [NoteDiagram] = []
        private var initial = true
        private var pendingInitialSource: Int?
        private var pendingRevealSource: Int?
        private var pendingLineReveal: SourceLineReveal?
        private var revealGeneration = 0
        private var pendingAnchor: (id: UInt64, source: Int, offset: Double)?
        var revealPending: Bool { pendingRevealSource != nil }
        var pendingRevealLocation: Int? { pendingRevealSource }
        var pendingRevealOffset: CGFloat? { pendingRevealViewportOffset }
        #if DEBUG
        var inspectionSource: String { source }
        var inspectionKnowledge: KnowledgeMarkupInfo? { knowledge }
        #endif

        func update(_ input: ReadingText) {
            let changed = self.input?.document !== input.document
            let pathChanged = self.input?.path != input.path
            let tokenChanged = self.input?.refreshToken != input.refreshToken
            let staleText = input.document.textRevision != input.document.revision
            let indexChanged = self.input?.knowledgeVersion != input.knowledgeVersion
                && (staleText || input.document.text.contains("[["))
            if changed { detach(); model = nil; ranges = []; readingCodeSourceRanges = []; omittedOffsets = [:]; insertedPlaceholders = [:]; fallbacks = []; rendered = []; initial = true }
            else if pathChanged { model = nil }
            self.input = input
            guard let view else { return }
            view.representedPath = input.path; view.representedDocument = ObjectIdentifier(input.document)
            view.representedFileKindOverride = input.document.fileKind
            view.representedSyntaxLanguageOverride = input.document.plainTextSyntaxLanguage
            view.isStandaloneDocument = input.document.isStandalone
            view.bodyFontSize = input.fontSize
            view.bodyFontFamily = input.bodyFont
            view.codeFontFamily = input.codeFont
            view.updateColumnInset()
            view.sourceStyling = styling; view.textLayoutManager?.delegate = self
            view.setAccessibilityLabel(L10n.string("Note, Reading"))
            input.document.viewOwner = self
            input.document.onStateChange = nil
            input.document.onReload = { [weak self] _ in self?.refresh() }
            input.document.onClosing = { [weak self] in self?.detach() }
            view.onWidthOrThemeChange = { [weak self, weak view] in
                guard let self, let view else { return }
                let dark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
                let contrast = view.increasedContrast
                let widthChanged = abs(width - view.layoutContentWidth) > 0.25
                let themeOrScrollerChanged = self.dark != dark || self.increasedContrast != contrast || scrollerStyle != view.formulaScrollerStyle
                if themeOrScrollerChanged || (widthChanged && model == nil) {
                    refresh()
                } else if widthChanged {
                    scheduleDebouncedRefresh(delay: .milliseconds(75))
                }
            }
            #if DEBUG
            view.onFreshRender = { [weak self] in
                guard let self else { return }
                await self.input?.service.discardPrevious()
                for index in self.rendered.indices { self.rendered[index].previous = nil }
                self.refresh(force: true)
            }
            #endif
            view.onSourceRange = { [weak self, weak view] ordinal, range in
                guard let self, let view, !view.compositionActive, let input = self.input,
                      let block = self.rendered.first(where: { $0.ordinal == ordinal }),
                      block.revision == input.document.revision else { return }
                let viewportOffset: CGFloat? = view.diagramViews[ordinal].flatMap { diagramView in
                    if let hitRect = diagramView.lastInteractionRectInSelf {
                        let inHost = diagramView.convert(hitRect, to: view)
                        return view.viewportOffsetForRect(inHost) ?? view.viewportOffsetForRect(diagramView.frame)
                    }
                    return view.viewportOffsetForRect(diagramView.frame)
                }
                _ = self.requestEditingEntry(
                    sourceStart: range.location,
                    selectionLength: range.length,
                    viewportOffset: viewportOffset,
                    entryTarget: .sourceBlock
                )
            }
            view.onReadingDiagramDoubleClick = { [weak self, weak view] ordinal in
                guard let self, let view, !view.compositionActive, let input = self.input,
                      let block = self.rendered.first(where: { $0.ordinal == ordinal }),
                      block.revision == input.document.revision else { return }
                let viewportOffset = view.diagramViews[ordinal].flatMap { view.viewportOffsetForRect($0.frame) }
                _ = self.requestEditingEntry(
                    sourceStart: Int(block.sourceStart),
                    selectionLength: 0,
                    viewportOffset: viewportOffset,
                    entryTarget: .sourceBlock
                )
            }
            view.onToggle = { [weak self] ordinal, id in
                guard let self, let index = rendered.firstIndex(where: { $0.ordinal == ordinal }) else { return }
                if rendered[index].collapsed.contains(id) { rendered[index].collapsed.remove(id) }
                else { rendered[index].collapsed.insert(id) }
                input.remember(ordinal, rendered[index].collapsed.sorted()); refresh(force: true)
            }
            view.onFocus = { [weak self] ordinal in self?.input?.onFocus?(ordinal) }
            view.onPaneActivate = input.onActivate
            view.onOpenLink = { [weak self] _, target, heading in
                self?.input?.openLink?(target, heading)
            }
            view.exportRequestProvider = { [weak self] ordinal in
                guard let self, let input = self.input,
                      let block = self.rendered.first(where: { $0.ordinal == ordinal }),
                      let prepared = block.prepared else { return nil }
                return DiagramExportRequest(prepared: prepared, note: input.path, ordinal: ordinal) {
                    try await Task.detached(priority: .userInitiated) {
                        try DiagramExport.renderSVG(prepared: prepared)
                    }.value
                }
            }
            installScrollObserver(for: view)
            if tokenChanged, view.window != nil, view.hasSettledContentWidth { refresh(force: true) }
            else if (changed || model?.revision != input.document.revision || size != input.fontSize
                     || bodyFont != input.bodyFont || codeFont != input.codeFont),
               view.window != nil, view.hasSettledContentWidth { refresh() }
            else if indexChanged, view.window != nil, view.hasSettledContentWidth { scheduleDebouncedRefresh() }
        }
        private func installScrollObserver(for view: DiagramTextView) {
            guard scrollObserver == nil, let clip = view.enclosingScrollView?.contentView else { return }
            clip.postsBoundsChangedNotifications = true
            scrollObserver = NotificationCenter.default.addObserver(
                forName: NSView.boundsDidChangeNotification, object: clip, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.scheduleActiveHeadingSync() }
            }
        }
        private func scheduleActiveHeadingSync() {
            guard outlineScrollTask == nil, let input, !input.document.headings.isEmpty else { return }
            outlineScrollTask = Task { @MainActor [weak self] in
                try? await Task.sleep(for: .milliseconds(60))
                guard let self, !Task.isCancelled else { return }
                self.outlineScrollTask = nil
                self.syncActiveHeading()
            }
        }
        func syncActiveHeading() {
            guard let view, let input, !ranges.isEmpty, !input.document.headings.isEmpty else { return }
            let visible = view.effectiveVisibleRect
            let x = view.textContainerInset.width + 1
            let y = max(visible.minY + 18, view.textContainerInset.height + 1)
            let rawPos = view.characterIndexForInsertion(at: CGPoint(x: x, y: y))
            let position: Int?
            if rawPos != NSNotFound, rawPos >= 0, rawPos < view.sourceUTF16Length {
                position = rawPos
            } else {
                position = visibleInsertionPosition()
            }
            if let position, let sourceOffset = sourcePosition(at: position) {
                input.document.updateActiveHeading(for: sourceOffset)
            }
        }
        func scheduleDebouncedRefresh(delay: Duration = .milliseconds(75)) {
            guard let view, view.hasSettledContentWidth else { return }
            debounceTask?.cancel()
            pending = true
            view.diagramPending = true
            debounceTask = Task { @MainActor [weak self] in
                try? await Task.sleep(for: delay)
                guard !Task.isCancelled, let self else { return }
                self.debounceTask = nil
                self.refresh()
            }
        }
        func detach() {
            generation += 1; task?.cancel(); task = nil
            debounceTask?.cancel(); debounceTask = nil
            outlineScrollTask?.cancel(); outlineScrollTask = nil
            if let scrollObserver { NotificationCenter.default.removeObserver(scrollObserver); self.scrollObserver = nil }
            inFlightToken = nil; inFlightKey = nil; refreshQueued = false
            styling.reset()
            view?.clearAttachedContent()
            input?.document.hasPreparedDiagrams = false
            if input?.document.viewOwner === self {
                input?.document.onReload = nil; input?.document.onClosing = nil
                input?.document.onStateChange = nil; input?.document.viewOwner = nil
            }
            input = nil; model = nil; ranges = []; readingCodeSourceRanges = []; omittedOffsets = [:]; propertiesLabelDeltas = []; fallbacks = []; rendered = []; source = ""
            bodyFont = nil; codeFont = nil
            preparedMath = []; knowledge = nil
            pendingInitialSource = nil; pendingAnchor = nil
            pendingRevealSource = nil; pendingRevealViewportOffset = nil
        }
        func refresh(force: Bool = false) {
            debounceTask?.cancel(); debounceTask = nil
            guard let input, let view else { return }
            let width = view.layoutContentWidth
            guard view.hasSettledContentWidth else { return }
            let dark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            let contrast = view.increasedContrast
            if force { forcedGeneration &+= 1 }
            let sourceText = input.document.text
            // 编辑后镜像正文可能落后于 Rust 会话；此时不能按旧正文剪枝知识扫描。
            let staleText = input.document.textRevision != input.document.revision
            let hasLinks = staleText || sourceText.contains("[[")
            let version = hasLinks ? input.knowledgeVersion : 0
            let key = RefreshKey(revision: input.document.revision, width: width, dark: dark, increasedContrast: contrast,
                                 size: input.fontSize, bodyFont: input.bodyFont, codeFont: input.codeFont,
                                 scrollerStyle: view.formulaScrollerStyle.rawValue, forcedGeneration: forcedGeneration, knowledgeVersion: version)
            if let inFlightKey {
                guard key != inFlightKey, !refreshQueued else { return }
                refreshQueued = true
                generation += 1
                task?.cancel(); task = nil
                pending = true; view.diagramPending = true
                return
            }

            generation += 1; let token = generation
            inFlightToken = token; inFlightKey = key
            pending = true; view.diagramPending = true
            let began = ProcessInfo.processInfo.systemUptime
            if firstRefreshStartedAt == 0 { firstRefreshStartedAt = began }
            let themeChanged = self.dark != dark || self.increasedContrast != contrast
                || size != input.fontSize || bodyFont != input.bodyFont || codeFont != input.codeFont
                || scrollerStyle != view.formulaScrollerStyle
            let oldRendered = rendered
            let oldMath = size == input.fontSize ? preparedMath : []
            let oldTableMath = size == input.fontSize ? view.mediaBlocks.flatMap { $0.prepared.math.flatMap { $0 } } : []
            let oldModel = model
            let cachedKnowledge = model?.revision == input.document.revision && installedKnowledgeVersion == version ? knowledge : nil
            let handle = input.knowledgeHandle
            let scanKnowledge = staleText || hasLinks || sourceText.contains("#")
            let modelRevision = model?.revision ?? UInt64.max
            let io = input.document.io
            let queuedAt = ProcessInfo.processInfo.systemUptime
            submittedRequests += 1
            #if DEBUG
            view.layoutRefreshCount += 1
            #if HORTUS_DEBUG_INSPECTION
            DiagramInspection.recordScrollStability(event: "reading_refresh", view: view,
                                                     details: ["content_width": width])
            #endif
            #endif
            io.submit({ session in
                    let modelStart = ProcessInfo.processInfo.systemUptime
                    let wire = try session.readingModelSince(since: modelRevision)
                    let model: ReadingViewModel
                    if wire.deltaIndex == UInt64.max {
                        model = try ReadingViewModel(wire)
                    } else if let oldModel {
                        model = try oldModel.applying(wire)
                    } else {
                        throw CocoaError(.fileReadCorruptFile)
                    }
                    let modelTime = (ProcessInfo.processInfo.systemUptime - modelStart) * 1000
                    let snapshotStart = ProcessInfo.processInfo.systemUptime
                    let math = try session.mathBlocks()
                    // 镜像正文过时或存在图/公式时，快照提供与修订对齐的原文。
                    let snapshot = staleText || model.blocks.contains(where: \.diagram) || !math.isEmpty
                        ? try session.snapshot() : nil
                    let workerEnd = ProcessInfo.processInfo.systemUptime
                    let media = try session.mediaBlocks(width: width, size: input.fontSize)
                    let knowledge = cachedKnowledge ?? (scanKnowledge
                        ? handle?.knowledgeMarkup(path: input.path, text: snapshot?.text ?? sourceText) : nil)
                    return (model, snapshot, modelTime, (workerEnd - snapshotStart) * 1000,
                            modelStart, workerEnd, media, math, knowledge)
                }, completion: { [weak self, weak view] result in
                    guard let self, self.inFlightToken == token else { return }
                    guard let view, let input = self.input else { self.finishRefresh(token); return }
                    guard token == self.generation else { self.finishRefresh(token); return }
                    switch result {
                    case .success(let reading):
                        var phases: [String: Double] = [
                            "model_ffi_ms": reading.2,
                            "snapshot_ms": reading.3,
                            "io_queue_ms": (reading.4 - queuedAt) * 1000,
                            "io_resume_ms": (ProcessInfo.processInfo.systemUptime - reading.5) * 1000,
                        ]
                        var value = ReadingRefreshResult(model: reading.0, snapshot: reading.1, media: [], knowledge: reading.8, phases: phases)
                        if !reading.6.isEmpty || !reading.7.isEmpty || reading.1?.blocks.isEmpty == false {
                            self.task = Task { [weak self, weak view, oldRendered] in
                                do {
                                    let diagramStart = ProcessInfo.processInfo.systemUptime
                                    var diagrams: [NoteDiagram] = []
                                    if let snapshot = reading.1, !snapshot.blocks.isEmpty {
                                        diagrams = try await input.service.blocks(snapshot: snapshot, vault: input.vault,
                                                                                  note: input.path, core: input.core, documentIdentity: input.document.diagramIdentity)
                                        for i in diagrams.indices {
                                            if let old = oldRendered.first(where: { $0.ordinal == diagrams[i].ordinal }) {
                                                diagrams[i].inherit(old)
                                            }
                                            if let diagram = view?.diagramViews[diagrams[i].ordinal] {
                                                diagrams[i].viewport = diagram.viewportAnchors()
                                            }
                                        }
                                        diagrams = await input.service.render(source: snapshot.text,
                                            mmd: input.document.isMermaid, blocks: diagrams,
                                            width: width, dark: dark, requestGeneration: UInt64(token), fontGeneration: input.fontSize.bitPattern)
                                    }
                                    let media = await LocalImageCache.shared.prepare(reading.6, vault: input.vault,
                                        size: input.fontSize, mathService: input.mathService, previousMath: oldTableMath)
                                    var completed = ReadingRefreshResult(model: value.model, snapshot: value.snapshot, media: media, knowledge: value.knowledge, phases: value.phases)
                                    if !reading.7.isEmpty {
                                        completed.math = await input.mathService.prepare(reading.7, source: reading.1?.text ?? "", size: input.fontSize, width: width,
                                            displayText: value.model.text, previous: oldMath)
                                    }
                                    completed.phases["diagrams_ms"] = (ProcessInfo.processInfo.systemUptime - diagramStart) * 1000
                                    guard let self else { return }
                                    guard !Task.isCancelled, token == self.generation else {
                                        self.finishRefresh(token)
                                        return
                                    }
                                    self.install(completed, diagrams: diagrams, width: width, dark: dark,
                                                 themeChanged: themeChanged, token: token, began: began)
                                } catch {
                                    guard let self else { return }
                                    if token == self.generation {
                                        self.pending = false; view?.diagramPending = false
                                        view?.diagramIssue = String(describing: error)
                                    }
                                    self.finishRefresh(token)
                                }
                            }
                        } else {
                            phases["diagrams_ms"] = 0
                            value.phases = phases
                            self.install(value, diagrams: [], width: width, dark: dark,
                                         themeChanged: themeChanged, token: token, began: began)
                        }
                    case .failure(let error):
                        self.pending = false; view.diagramPending = false
                        view.diagramIssue = String(describing: error)
                        self.finishRefresh(token)
                    }
                }
            )
        }
        private func install(_ result: ReadingRefreshResult, diagrams: [NoteDiagram], width: Double,
                             dark: Bool, themeChanged: Bool, token: Int, began: Double) {
            // 后台回调并非原生输入事件；及时释放 TextKit 生成的 autoreleased 视口片段。
            autoreleasepool {
                installPrepared(result, diagrams: diagrams, width: width, dark: dark,
                                themeChanged: themeChanged, token: token, began: began)
            }
        }
        private func installPrepared(_ result: ReadingRefreshResult, diagrams: [NoteDiagram], width: Double,
                                     dark: Bool, themeChanged: Bool, token: Int, began: Double) {
            guard let view, let input = self.input else { finishRefresh(token); return }
            guard token == generation, result.model.revision == input.document.revision else {
                finishRefresh(token)
                refresh()
                return
            }
            // 阅读模型的 text 是显示文本；源码、任务与知识偏移必须用同一修订的快照原文。
            let live = result.snapshot?.text ?? input.document.text
            self.width = width; self.dark = dark; self.increasedContrast = view.increasedContrast
            size = input.fontSize; bodyFont = input.bodyFont; codeFont = input.codeFont; source = live
            input.document.adoptReadingText(live, revision: result.model.revision)
            scrollerStyle = view.formulaScrollerStyle
            let installStart = ProcessInfo.processInfo.systemUptime
            let oldUnresolved = unresolvedRanges(knowledge)
            knowledge = result.knowledge
            installedKnowledgeVersion = inFlightKey?.knowledgeVersion ?? 0
            let restyle = oldUnresolved != unresolvedRanges(knowledge) && model?.revision == result.model.revision
            view.readingFinderWillChangeContent()
            let formulas = install(result.model, diagrams: diagrams, math: result.math, width: width,
                                   themeChanged: themeChanged || restyle)
            let blockIndices = Dictionary(uniqueKeysWithValues: result.model.blocks.enumerated().map { ($0.element.id, $0.offset) })
            let items = result.media.compactMap { item -> NoteMedia? in
                guard let index = blockIndices[item.block.blockId], index < ranges.count else { return nil }
                let block = result.model.blocks[index]
                let rawLocal = Int(item.block.displayStart - block.displayStart)
                let local = projectedDisplayOffset(rawLocal, block: index)
                return NoteMedia(range: NSRange(location: ranges[index].location + local, length: Int(item.block.displayLength)), prepared: item)
            }
            view.installMedia(items, width: width, size: input.fontSize, vault: input.vault,
                              knowledge: knowledge, knowledgeVersion: installedKnowledgeVersion,
                              bodyFont: input.bodyFont, codeFont: input.codeFont,
                              onOpenLink: { [weak self] target, heading in self?.input?.openLink?(target, heading) },
                              onShowTag: { [weak self] tag in self?.input?.showTag?(tag) },
                              refresh: { [weak self] in self?.refresh(force: true) })
            let embeds = (knowledge?.links ?? []).filter {
                $0.embed && !$0.attachment && !$0.inDiagram
            }
            for (item, media) in zip(items, view.mediaViews) {
                guard item.prepared.block.imageWiki, item.prepared.reason.hasPrefix("embed."),
                      let handle = input.knowledgeHandle else { continue }
                let directUtf16 = UInt64(item.prepared.block.sourceStart)
                let fallbackUtf16 = Self.utf16Offset(byte: Int(item.prepared.block.sourceStart), in: live).map(UInt64.init)
                guard let link = embeds.first(where: { candidate in
                    (directUtf16 >= candidate.startUtf16 && directUtf16 < candidate.startUtf16 + candidate.lengthUtf16)
                        || (fallbackUtf16.map { $0 >= candidate.startUtf16 && $0 < candidate.startUtf16 + candidate.lengthUtf16 } ?? false)
                }) else { continue }
                let request = EmbedRequest(source: input.path, target: link.target, heading: link.heading,
                                           alias: link.alias, ancestors: [input.path], depth: 0,
                                           handle: handle, vault: input.vault, width: width, size: input.fontSize,
                                           dark: dark, service: input.service, mathService: input.mathService,
                                           knowledgeVersion: installedKnowledgeVersion,
                                           bodyFont: input.bodyFont, codeFont: input.codeFont)
                media.installEmbed(request,
                    open: { [weak self] path, heading in self?.input?.openResolvedLink?(path, heading) },
                    showTag: { [weak self] tag in self?.input?.showTag?(tag) })
            }
            view.installMath(formulas, width: width, size: input.fontSize)
            view.installFormulaAccessibility(formulas)
            view.readingFinderDidUpdateContent()
            preparedMath = result.math
            phaseMilliseconds = result.phases
            phaseMilliseconds["install_ms"] = (ProcessInfo.processInfo.systemUptime - installStart) * 1000
            rendered = diagrams; pending = false; view.diagramPending = false
            #if DEBUG
            view.layoutRenderCount += 1
            #if HORTUS_DEBUG_INSPECTION
            DiagramInspection.recordScrollStability(event: "reading_render", view: view)
            #endif
            #endif
            let layoutStart = ProcessInfo.processInfo.systemUptime
            if let pendingLine = pendingLineReveal ?? input.document.pendingLineReveal {
                pendingLineReveal = nil
                input.document.pendingLineReveal = nil
                pendingRevealSource = nil
                pendingRevealViewportOffset = nil
                pendingInitialSource = nil
                input.document.sourceAnchorViewportOffset = nil
                view.layoutSubtreeIfNeeded()
                revealLineRange(pendingLine)
            } else if let pending = pendingRevealSource {
                // 模型就绪前到达的更新 reveal 优先于初始锚点，较早的请求不能覆盖它。
                let preservedOffset = pendingRevealViewportOffset
                pendingRevealSource = nil
                pendingRevealViewportOffset = nil
                pendingInitialSource = nil
                input.document.sourceAnchorViewportOffset = nil
                // 先让滚动容器按新内容增高，再迁移视口；否则文末 reveal 没有可滚动距离。
                view.layoutSubtreeIfNeeded()
                reveal(source: pending, length: pendingRevealLength, viewportOffset: preservedOffset)
            } else if let source = pendingInitialSource {
                pendingInitialSource = nil
                let preservedOffset = input.document.sourceAnchorViewportOffset
                input.document.sourceAnchorViewportOffset = nil
                // 新视图已在文首；避免为零锚点重复迁移视口、重排首屏。
                view.layoutSubtreeIfNeeded()
                let length = input.document.sourceSelectionLength
                if source != 0 || length > 0 || preservedOffset != nil || view.effectiveVisibleRect.minY > 0.5 {
                    reveal(source: source, length: length, viewportOffset: preservedOffset)
                }
                #if DEBUG && HORTUS_DEBUG_INSPECTION
                if AnchorInspection.isActive {
                    var details = AnchorInspection.snapshot(view, document: input.document)
                    details["source"] = source
                    details["display"] = displayPosition(source: source)
                    details["eof_target"] = source >= input.document.text.utf16.count
                    AnchorInspection.record("initial_reveal", details)
                }
                #endif
            } else {
                view.layoutSubtreeIfNeeded()
                if let anchor = pendingAnchor {
                    pendingAnchor = nil
                    restore(anchor)
                }
            }
            phaseMilliseconds["layout_ms"] = (ProcessInfo.processInfo.systemUptime - layoutStart) * 1000
            let displayStart = ProcessInfo.processInfo.systemUptime
            view.displayIfNeeded()
            phaseMilliseconds["display_ms"] = (ProcessInfo.processInfo.systemUptime - displayStart) * 1000
            phaseMilliseconds["main_block_ms"] = (ProcessInfo.processInfo.systemUptime - installStart) * 1000
            displayedAt = ProcessInfo.processInfo.systemUptime
            latencyMilliseconds = (displayedAt - began) * 1000
            syncActiveHeading()
            #if DEBUG && HORTUS_DEBUG_INSPECTION
            (NSApp.delegate as? AppDelegate)?.inspectWhenReady()
            #endif
            finishRefresh(token)
        }

        private func finishRefresh(_ token: Int) {
            guard inFlightToken == token else { return }
            inFlightToken = nil; inFlightKey = nil
            guard refreshQueued else { return }
            refreshQueued = false
            refresh()
        }
        private func install(_ next: ReadingViewModel, diagrams: [NoteDiagram], math: [PreparedMathBlock], width: Double, themeChanged: Bool) -> [NoteMath] {
            guard let view, let storage = view.textStorage, let input else { return [] }
            let assemblyStart = ProcessInfo.processInfo.systemUptime
            let anchor = visibleAnchor()
            let old = model
            let isMmdDocument = input.document.isMermaid
            let hasProperties: Bool = {
                guard next.text.hasPrefix("\u{e000}"),
                      let firstBlock = next.blocks.first,
                      firstBlock.displayStart == 0,
                      !firstBlock.runRange.isEmpty else { return false }
                let firstRun = next.run(at: firstBlock.runRange.lowerBound)
                return firstRun.start == 0 && (firstRun.mask & 16384) != 0
            }()
            var fallback = [Bool](repeating: false, count: next.blocks.count)
            var ordinal: UInt32 = 0
            for (index, block) in next.blocks.enumerated() where block.diagram {
                ordinal += 1
                if diagrams.first(where: { $0.ordinal == ordinal })?.prepared == nil {
                    fallback[index] = true
                }
            }
            // 仅宽度变化且文档修订、外观与图表回退集合未变时，跳过全量文本/runs/codeBlocks/callouts 重装。
            if !themeChanged, let old, old.revision == next.revision,
               old.blocks.count == next.blocks.count, fallback == self.fallbacks,
               ranges.count == next.blocks.count, !ranges.isEmpty {
                var nextDiagrams: [NoteDiagram] = []
                var nextOrd: UInt32 = 0
                for (index, block) in next.blocks.enumerated() where block.diagram {
                    nextOrd += 1
                    if var diagram = diagrams.first(where: { $0.ordinal == nextOrd }), diagram.prepared != nil {
                        diagram.range = ranges[index]
                        diagram.tailStart = ranges[index].location
                        nextDiagrams.append(diagram)
                    }
                }
                let indices = Dictionary(uniqueKeysWithValues: next.blocks.enumerated().map { ($0.element.id, $0.offset) })
                let formulas = math.compactMap { item -> NoteMath? in
                    guard let index = indices[item.block.blockId] else { return nil }
                    let rawLocal = Int(item.block.displayStart - next.blocks[index].displayStart)
                    let removed = omittedOffsets[index]?.filter { $0 < rawLocal }.count ?? 0
                    let added = insertedPlaceholders[index]?.filter { $0.rawLocal <= rawLocal }.reduce(0) { $0 + $1.length } ?? 0
                    let local = rawLocal - removed + added
                    return NoteMath(range: NSRange(location: ranges[index].location + local, length: Int(item.block.displayLength)),
                                    prepared: item, offset: local)
                }
                changedCharacters = 0
                view.installInlineMath(formulas.filter { !$0.prepared.block.block }, width: width, size: input.fontSize, replacing: nil)
                view.invalidateInlineMath()
                model = next
                view.install(nextDiagrams)
                input.document.hasPreparedDiagrams = view.blocks.contains { $0.prepared != nil }
                view.needsLayout = true
                if let anchor {
                    pendingAnchor = anchor
                }
                return formulas
            }
            var mutableDisplayText: NSMutableString?
            var blockLengths = [Int](repeating: 0, count: next.blocks.count)
            var labelDeltas = [Int](repeating: 0, count: next.blocks.count)
            var nextOmittedOffsets: [Int: [Int]] = [:]
            var nextInsertedPlaceholders: [Int: [ReadingInjectedCodePlaceholder]] = [:]
            var displayShift = 0
            let mayHaveInlineComments: Bool = {
                let utf8 = source.utf8
                var prev: UInt8 = 0
                for byte in utf8 {
                    if (prev == 0x25 && byte == 0x25) || (prev == 0x3C && byte == 0x21) { return true }
                    prev = byte
                }
                return false
            }()
            let sourceText = source as NSString
            let nextNSString = next.text as NSString
            var calloutTitles: [Int: [Range<Int>]] = [:]
            var calloutTitleKinds: [Int: [(rawRange: Range<Int>, kind: CalloutKind)]] = [:]
            var blockProjections: [[ReadingBlockHelpers.RunProjection]] = []
            blockProjections.reserveCapacity(next.blocks.count)
            for (index, block) in next.blocks.enumerated() {
                let projections = block.runRange.map { runIdx -> ReadingBlockHelpers.RunProjection in
                    let run = next.run(at: runIdx)
                    return ReadingBlockHelpers.RunProjection(
                        start: run.start,
                        length: run.length,
                        sourceStart: run.sourceStart,
                        sourceLength: run.sourceLength,
                        mask: run.mask
                    )
                }
                blockProjections.append(projections)
                let originalLength = Int(block.displayLength)
                let displayStart = Int(block.displayStart) + displayShift
                if fallback[index] {
                    let sourceRange = NSRange(location: Int(block.sourceStart), length: Int(block.sourceLength))
                    // 旧正文或损坏的块范围不能越过当前权威正文，宁可显示空块也不能抛 NSRangeException。
                    let replacement = NSMaxRange(sourceRange) <= sourceText.length
                        ? sourceText.substring(with: sourceRange) : ""
                    let mutable: NSMutableString
                    if let existing = mutableDisplayText { mutable = existing }
                    else { mutable = NSMutableString(string: next.text); mutableDisplayText = mutable }
                    mutable.replaceCharacters(in: NSRange(location: displayStart, length: originalLength), with: replacement)
                    blockLengths[index] = (replacement as NSString).length
                } else if hasProperties && block.displayStart == 0 {
                    let label = L10n.string("Properties")
                    labelDeltas[index] = (label as NSString).length - 1
                    let mutable: NSMutableString
                    if let existing = mutableDisplayText { mutable = existing }
                    else { mutable = NSMutableString(string: next.text); mutableDisplayText = mutable }
                    mutable.replaceCharacters(in: NSRange(location: displayStart, length: 1), with: label)
                    blockLengths[index] = originalLength + labelDeltas[index]
                } else {
                    var removedLocal: [Int] = []
                    if mayHaveInlineComments, !block.diagram && projections.count >= 2 {
                        let firstRun = projections[0]
                        if firstRun.mask & 32 == 0 {
                            var prev = firstRun
                            for runIndex in 1..<projections.count {
                                let curr = projections[runIndex]
                                let prevEnd = Int(block.displayStart + prev.start + prev.length)
                                let currStart = Int(block.displayStart + curr.start)
                                if prev.length > 0 && curr.length > 0 && prevEnd == currStart
                                    && prevEnd > 0 && currStart < nextNSString.length
                                    && nextNSString.character(at: prevEnd - 1) == 0x20
                                    && nextNSString.character(at: currStart) == 0x20 {
                                    let gapStart = Int(block.sourceStart + prev.sourceStart + prev.sourceLength)
                                    let gapEnd = Int(block.sourceStart + curr.sourceStart)
                                    if gapEnd > gapStart && gapEnd <= sourceText.length {
                                        let gap = sourceText.substring(with: NSRange(location: gapStart, length: gapEnd - gapStart))
                                        if gap.contains("%%") || gap.contains("<!--") {
                                            removedLocal.append(Int(curr.start))
                                        }
                                    }
                                }
                                prev = curr
                            }
                        }
                    }
                    for run in projections {
                        if let anchor = ReadingBlockHelpers.inspectCalloutTitleRun(
                            run: run,
                            blockDisplayStart: Int(block.displayStart),
                            blockSourceStart: Int(block.sourceStart),
                            rawDisplayText: nextNSString,
                            sourceText: sourceText
                        ) {
                            removedLocal.append(contentsOf: anchor.omittedLocal)
                            if let formatted = anchor.formattedDefaultTitle {
                                let mutable: NSMutableString
                                if let existing = mutableDisplayText { mutable = existing }
                                else { mutable = NSMutableString(string: next.text); mutableDisplayText = mutable }
                                mutable.replaceCharacters(
                                    in: NSRange(location: displayStart + formatted.localStart, length: formatted.replacement.utf16.count),
                                    with: formatted.replacement
                                )
                            }
                            calloutTitles[index, default: []].append(anchor.rawRange)
                            calloutTitleKinds[index, default: []].append((rawRange: anchor.rawRange, kind: anchor.kind))
                        } else if run.length == 3 {
                            let local = Int(run.start)
                            let start = Int(block.displayStart + run.start)
                            let end = start + Int(run.length)
                            if start >= 0, end <= nextNSString.length,
                               nextNSString.character(at: start) == 0x0A,
                               nextNSString.character(at: start + 1) == 0xFFFC,
                               nextNSString.character(at: start + 2) == 0x0A {
                                let sourceRange = NSRange(location: Int(block.sourceStart + run.sourceStart), length: Int(run.sourceLength))
                                guard NSMaxRange(sourceRange) <= sourceText.length else { continue }
                                let line = sourceText.lineRange(for: sourceRange)
                                let before = NSRange(location: line.location, length: sourceRange.location - line.location)
                                let after = NSRange(location: NSMaxRange(sourceRange), length: NSMaxRange(line) - NSMaxRange(sourceRange))
                                guard sourceText.substring(with: before).trimmingCharacters(in: .whitespaces).isEmpty,
                                      sourceText.substring(with: after).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
                                removedLocal.append(local)
                                if end < nextNSString.length, [0x0A, 0x0D].contains(nextNSString.character(at: end)) {
                                    removedLocal.append(local + 2)
                                }
                            }
                        }
                    }
                    removedLocal = Array(Set(removedLocal)).sorted()
                    if !removedLocal.isEmpty {
                        let mutable: NSMutableString
                        if let existing = mutableDisplayText { mutable = existing }
                        else { mutable = NSMutableString(string: next.text); mutableDisplayText = mutable }
                        for localOffset in removedLocal.reversed() {
                            let pos = displayStart + localOffset
                            if pos >= 0 && pos < mutable.length {
                                mutable.deleteCharacters(in: NSRange(location: pos, length: 1))
                            }
                        }
                        nextOmittedOffsets[index] = removedLocal
                    }
                    var emptyPlaceholders = (!isMmdDocument && !block.diagram)
                        ? ReadingBlockHelpers.detectEmptyFencedCodeBlocks(
                            in: sourceText,
                            blockSourceStart: Int(block.sourceStart),
                            blockSourceLength: Int(block.sourceLength),
                            blockDisplayLength: originalLength,
                            runs: projections
                        )
                        : []
                    var insertedTotal = 0
                    if !emptyPlaceholders.isEmpty {
                        let mutable: NSMutableString
                        if let existing = mutableDisplayText { mutable = existing }
                        else { mutable = NSMutableString(string: next.text); mutableDisplayText = mutable }
                        var basePositions: [Int] = []
                        basePositions.reserveCapacity(emptyPlaceholders.count)
                        for i in emptyPlaceholders.indices {
                            let raw = emptyPlaceholders[i].rawLocal
                            let removedBefore = removedLocal.filter { $0 < raw }.count
                            let basePos = raw - removedBefore
                            basePositions.append(basePos)
                            emptyPlaceholders[i].projectedLocal = basePos + insertedTotal
                            insertedTotal += emptyPlaceholders[i].length
                        }
                        for i in emptyPlaceholders.indices.reversed() {
                            let pos = min(max(0, displayStart + basePositions[i]), mutable.length)
                            mutable.insert("\u{200b}\n", at: pos)
                        }
                        nextInsertedPlaceholders[index] = emptyPlaceholders
                    }
                    blockLengths[index] = originalLength - removedLocal.count + insertedTotal
                }
                displayShift += blockLengths[index] - originalLength
            }
            let unresolved = unresolvedRanges(knowledge)
            var nextRanges: [NSRange] = [], nextDiagrams: [NoteDiagram] = [], runs: [SourceStyleRun] = []
            nextRanges.reserveCapacity(next.blocks.count)
            var offset = 0
            ordinal = 0
            for (index, block) in next.blocks.enumerated() {
                var diagram: NoteDiagram?
                if block.diagram { ordinal += 1; diagram = diagrams.first { $0.ordinal == ordinal } }
                let length = blockLengths[index]
                let range = NSRange(location: offset, length: length)
                nextRanges.append(range)
                if var diagram {
                    diagram.range = range; diagram.tailStart = offset; nextDiagrams.append(diagram)
                }
                if fallback[index] { runs.append(SourceStyleRun(start: UInt64(offset), length: UInt64(length), mask: 32)) }
                else {
                    for runIndex in block.runRange {
                        let run = next.run(at: runIndex)
                        let rawStart = Int(run.start)
                        var start = rawStart
                        var runLength = Int(run.length)
                        if labelDeltas[index] != 0 {
                            if start == 0 && run.mask == SourceStyleMask.frontmatter.rawValue {
                                runLength += labelDeltas[index]
                            } else if start >= 1 {
                                start += labelDeltas[index]
                            }
                        } else {
                            if !nextOmittedOffsets.isEmpty, let removed = nextOmittedOffsets[index] {
                                let removedBefore = removed.filter { $0 < start }.count
                                let removedInside = removed.filter { $0 >= start && $0 < start + runLength }.count
                                start -= removedBefore
                                runLength = max(0, runLength - removedInside)
                            }
                            if let placeholders = nextInsertedPlaceholders[index] {
                                let addedBefore = placeholders.filter { $0.rawLocal <= rawStart }.reduce(0) { $0 + $1.length }
                                start += addedBefore
                            }
                        }
                        if runLength == 0 { continue }
                        let sourceStart = Int(block.sourceStart + run.sourceStart)
                        var mask = SourceStyleMask(rawValue: run.mask)
                        if calloutTitles[index]?.contains(where: {
                            Int(run.start) < $0.upperBound && Int(run.start + run.length) > $0.lowerBound
                        }) == true {
                            mask.formUnion([.calloutTitle, .callout])
                        }
                        if mask.contains(.wiki), let index = unresolved.firstIndex(endingAfter: sourceStart),
                           unresolved[index].contains(sourceStart) { mask.insert(.unresolved) }
                        // An empty quote line projects to a newline whose Rust run has no quote bit.
                        // Recover the container from the mapped source line to keep the rule continuous.
                        if !mask.containsAny([.frontmatter, .quote]), run.length == run.sourceLength,
                           sourceStart < sourceText.length,
                           [0x0A, 0x0D].contains(sourceText.character(at: sourceStart)) {
                            let line = sourceText.lineRange(for: NSRange(location: sourceStart, length: 0))
                            let raw = sourceText.substring(with: line)
                            if MacTextUtilities.isEmptyQuoteLine(raw) {
                                let newline = min(runLength, NSMaxRange(line) - sourceStart)
                                runs.append(SourceStyleRun(start: UInt64(offset + start), length: UInt64(newline), mask: mask.union(.quote).rawValue))
                                start += newline
                                runLength -= newline
                            }
                        }
                        if runLength > 0 {
                            runs.append(SourceStyleRun(start: UInt64(offset + start), length: UInt64(runLength), mask: mask.rawValue))
                        }
                    }
                    if let placeholders = nextInsertedPlaceholders[index] {
                        for placeholder in placeholders {
                            runs.append(SourceStyleRun(
                                start: UInt64(offset + placeholder.projectedLocal),
                                length: UInt64(placeholder.length),
                                mask: placeholder.mask.rawValue
                            ))
                        }
                    }
                }
                offset += length
            }
            let displayedText = mutableDisplayText.map { $0 as String } ?? next.text
            let assemblyMilliseconds = (ProcessInfo.processInfo.systemUptime - assemblyStart) * 1000
            var prefix = 0, suffix = 0
            if !themeChanged, let old {
                while prefix < min(old.blocks.count, next.blocks.count), old.blocks[prefix].id == next.blocks[prefix].id,
                      self.fallbacks[prefix] == fallback[prefix] { prefix += 1 }
                while suffix < min(old.blocks.count, next.blocks.count) - prefix {
                    let a = old.blocks.count - 1 - suffix, b = next.blocks.count - 1 - suffix
                    if old.blocks[a].id != next.blocks[b].id || self.fallbacks[a] != fallback[b] { break }
                    suffix += 1
                }
            }
            styling.installReading(runs, size: input.fontSize, bodyFont: input.bodyFont, codeFont: input.codeFont)
            let readingCallouts = ReadingBlockHelpers.buildCalloutDescriptors(
                displayedText: displayedText,
                displayRanges: nextRanges,
                calloutTitleKinds: calloutTitleKinds,
                omittedOffsets: nextOmittedOffsets,
                insertedPlaceholders: nextInsertedPlaceholders,
                labelDeltas: labelDeltas,
                styling: styling
            )
            styling.installReadingCallouts(readingCallouts)
            var nextCodeSourceRanges: [ReadingCodeSourceRange] = []
            let readingCodeBlocks: [CodeBlockDescriptor] = {
                guard !isMmdDocument else { return [] }
                var found: [CodeBlockDescriptor] = []
                for (index, block) in next.blocks.enumerated() where !block.diagram && !fallback[index] {
                    let extracted = ReadingBlockHelpers.extractCodeBlocks(
                        blockSourceStart: Int(block.sourceStart),
                        blockSourceLength: Int(block.sourceLength),
                        blockDisplayStart: nextRanges[index].location,
                        blockDisplayLength: nextRanges[index].length,
                        runs: blockProjections[index],
                        sourceText: sourceText,
                        omittedOffsets: nextOmittedOffsets[index] ?? [],
                        placeholders: nextInsertedPlaceholders[index] ?? [],
                        labelDelta: labelDeltas[index]
                    )
                    found.append(contentsOf: extracted.descriptors)
                    nextCodeSourceRanges.append(contentsOf: extracted.sourceRanges)
                }
                return found.sorted { $0.bodyRange.location < $1.bodyRange.location }
            }()
            readingCodeSourceRanges = nextCodeSourceRanges.sorted { $0.displayBody.location < $1.displayBody.location }
            styling.installReadingCodeBlocks(readingCodeBlocks)
            let indices = Dictionary(uniqueKeysWithValues: next.blocks.enumerated().map { ($0.element.id, $0.offset) })
            let formulas = math.compactMap { item -> NoteMath? in
                guard let index = indices[item.block.blockId] else { return nil }
                let rawLocal = Int(item.block.displayStart - next.blocks[index].displayStart)
                let removed = nextOmittedOffsets[index]?.filter { $0 < rawLocal }.count ?? 0
                let added = nextInsertedPlaceholders[index]?.filter { $0.rawLocal <= rawLocal }.reduce(0) { $0 + $1.length } ?? 0
                let local = rawLocal - removed + added
                return NoteMath(range: NSRange(location: nextRanges[index].location + local, length: Int(item.block.displayLength)),
                                prepared: item, offset: local)
            }
            let replacedStart = prefix < ranges.count ? ranges[prefix].location : storage.length
            let replacedEnd = suffix > 0 ? ranges[ranges.count - suffix].location : storage.length
            view.installInlineMath(formulas.filter { !$0.prepared.block.block }, width: width, size: input.fontSize,
                replacing: NSRange(location: replacedStart, length: replacedEnd - replacedStart))
            changedCharacters = 0
            if prefix + suffix < next.blocks.count || old?.blocks.count != next.blocks.count || themeChanged {
                let start = old == nil ? 0 : (prefix < ranges.count ? ranges[prefix].location : storage.length)
                let end = suffix > 0 ? ranges[ranges.count - suffix].location : storage.length
                let textLength = (displayedText as NSString).length
                let replacementStart = prefix < nextRanges.count ? nextRanges[prefix].location : textLength
                let replacementEnd = suffix > 0 ? nextRanges[nextRanges.count - suffix].location : textLength
                let replacementText = (displayedText as NSString).substring(with: NSRange(location: replacementStart, length: replacementEnd - replacementStart))
                let baseAttrs = styling.style(0)
                let replacement = NSMutableAttributedString(string: replacementText, attributes: baseAttrs)
                // 存储只含显示文字；段落被原生视口请求时才附加同一套语义样式。
                changedCharacters = replacement.length
                view.diagramStorage?.performEditingTransaction { storage.replaceCharacters(in: NSRange(location: start, length: end - start), with: replacement) }
                if themeChanged {
                    view.reconfigureVisibleFragments()
                    if let diagramStorage = view.diagramStorage {
                        view.textLayoutManager?.invalidateLayout(for: diagramStorage.documentRange)
                    }
                }
            }
            view.invalidateInlineMath()
            phaseMilliseconds["swift_assembly_ms"] = assemblyMilliseconds
            phaseMilliseconds["text_storage_ms"] = (ProcessInfo.processInfo.systemUptime - assemblyStart) * 1000 - assemblyMilliseconds
            model = next; ranges = nextRanges; omittedOffsets = nextOmittedOffsets; insertedPlaceholders = nextInsertedPlaceholders; propertiesLabelDeltas = labelDeltas; fallbacks = fallback; view.sourceUTF16Length = storage.length
            view.install(nextDiagrams)
            input.document.hasPreparedDiagrams = view.blocks.contains { $0.prepared != nil }
            view.needsLayout = true
            if initial {
                initial = false; pendingInitialSource = input.document.sourceAnchor
            } else if let anchor {
                pendingAnchor = anchor
            }
            return formulas
        }
        func restore(_ anchor: (id: UInt64, source: Int, offset: Double)) {
            guard let view, let clip = view.enclosingScrollView?.contentView, let model else { return }
            let index = model.blocks.firstIndex(where: { $0.id == anchor.id })
                ?? model.blocks.firstIndex(where: { Int($0.sourceStart + $0.sourceLength) > anchor.source })
            guard let index else { return }
            for _ in 0..<3 {
                view.layoutSubtreeIfNeeded()
                let target = rect(at: ranges[index].location)
                let delta = target.minY - view.effectiveVisibleRect.minY - anchor.offset
                if abs(delta) <= 0.25 { break }
                let clampedY = min(view.maxScrollY, max(view.minScrollY, clip.bounds.origin.y + delta))
                clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: clampedY))
                view.enclosingScrollView?.reflectScrolledClipView(clip)
            }
            #if DEBUG && HORTUS_DEBUG_INSPECTION
            if AnchorInspection.isActive {
                var details = AnchorInspection.snapshot(view, document: input?.document)
                details["restore_block"] = String(describing: anchor.id)
                details["restore_source"] = anchor.source
                details["restore_offset"] = anchor.offset
                AnchorInspection.record("restore", details)
            }
            #endif
        }
        var sourceLength: Int { cachedSourceUTF16Length }

        /// 文末只在滚动视口确实到达底部时才是有效锚点；首次打开时视图高度尚小于内容高度。
        func atDocumentBottom() -> Bool {
            guard let view else { return false }
            let visible = view.effectiveVisibleRect
            guard visible.minY > 0.5 else { return false }
            let content = max(view.frame.height,
                              (view.textLayoutManager?.usageBoundsForTextContainer.maxY ?? 0) + view.textContainerInset.height * 2)
            return visible.maxY >= content - view.textContainerInset.height - 0.5
        }

        /// 命中测试在顶部内边距或图块/表格/公式块上可能返回 0 或文末；优先校验覆盖顶部的已挂载替换视图与片段几何。
        func visibleInsertionPosition() -> Int? {
            guard let view, !ranges.isEmpty else { return nil }
            let visible = view.effectiveVisibleRect
            let topProbeY = max(visible.minY + 1, view.textContainerInset.height + 1)
            // 1. 视口顶部恰好落在图表、表格/媒体或块级公式上时，直接返回该块的显示起点，避免命中测试回退为 0。
            if visible.minY > 0.5 {
                var overlayHit: (minY: CGFloat, location: Int)?
                func considerOverlay(_ frame: CGRect, location: Int) {
                    guard location >= 0, location < view.sourceUTF16Length,
                          frame.minY <= topProbeY + 2, frame.maxY > visible.minY + 0.5 else { return }
                    if overlayHit == nil || frame.minY < overlayHit!.minY {
                        overlayHit = (frame.minY, location)
                    }
                }
                for block in view.blocks {
                    if let diagramView = view.diagramViews[block.ordinal], !diagramView.isHidden {
                        considerOverlay(diagramView.frame, location: block.range.location)
                    }
                }
                for (item, mediaView) in zip(view.mediaBlocks, view.mediaViews) where !mediaView.isHidden {
                    considerOverlay(mediaView.frame, location: item.range.location)
                }
                for mathView in view.mathViews where !mathView.isHidden {
                    considerOverlay(mathView.frame, location: mathView.item.range.location)
                }
                if let overlayHit { return overlayHit.location }
            }
            // 2. 常规正文使用原生命中测试并用实际片段校验是否确实位于可视区。
            let x = view.textContainerInset.width + 1
            let candidates = [topProbeY, visible.minY + 1, visible.minY + 16]
            for y in candidates {
                let position = view.characterIndexForInsertion(at: CGPoint(x: x, y: y))
                guard position != NSNotFound, position >= 0, position < view.sourceUTF16Length,
                      ranges.contains(where: { NSLocationInRange(position, $0) }) else { continue }
                let target = rect(at: position)
                if !target.isEmpty, target.maxY > visible.minY + 0.5, target.minY < visible.maxY - 0.5 { return position }
            }
            // 3. TextKit 2 片段直接按坐标查询，覆盖替换片段或段落间距处的命中空洞。
            if let manager = view.textLayoutManager, let content = manager.textContentManager {
                for y in candidates {
                    let point = CGPoint(x: max(0, x - view.textContainerInset.width),
                                        y: max(0, y - view.textContainerInset.height))
                    if let fragment = manager.textLayoutFragment(for: point) {
                        let offset = content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location)
                        if offset >= 0, offset < view.sourceUTF16Length {
                            let target = fragment.layoutFragmentFrame.offsetBy(dx: view.textContainerInset.width, dy: view.textContainerInset.height)
                            if !target.isEmpty, target.maxY > visible.minY + 0.5, target.minY < visible.maxY - 0.5 {
                                return offset
                            }
                        }
                    }
                }
            }
            // 4. 命中测试仍不可信时，退到与视口顶部相交的块起点。
            let content = max(view.frame.height,
                              (view.textLayoutManager?.usageBoundsForTextContainer.maxY ?? 0) + view.textContainerInset.height * 2)
            for index in ranges.indices {
                let topRect = rect(at: ranges[index].location)
                guard !topRect.isEmpty else { continue }
                let nextTop = index + 1 < ranges.count ? rect(at: ranges[index + 1].location).minY : content
                let bottom = max(topRect.maxY, nextTop > topRect.minY ? nextTop : content)
                if bottom > visible.minY + 0.5, topRect.minY < visible.maxY - 0.5 { return ranges[index].location }
            }
            return nil
        }

        private func originalDisplayOffset(_ offset: Int, block: Int) -> Int {
            let delta = propertiesLabelDeltas[block]
            var local = delta == 0 ? offset : max(0, offset - delta)
            if let placeholders = insertedPlaceholders[block] {
                var subtracted = 0
                for p in placeholders where p.projectedLocal + p.length <= local {
                    subtracted += p.length
                }
                local = max(0, local - subtracted)
            }
            if let omitted = omittedOffsets[block] {
                for offset in omitted where offset <= local { local += 1 }
            }
            return local
        }

        private func projectedDisplayOffset(_ offset: Int, block: Int) -> Int {
            let removed = omittedOffsets[block]?.filter { $0 < offset }.count ?? 0
            let added = insertedPlaceholders[block]?.filter { $0.rawLocal <= offset }.reduce(0) { $0 + $1.length } ?? 0
            return offset - removed + added + (offset > 0 ? propertiesLabelDeltas[block] : 0)
        }

        func sourcePosition(at position: Int) -> Int? {
            guard let model, !ranges.isEmpty, let view,
                  position != NSNotFound, position >= 0, position <= view.sourceUTF16Length else { return nil }
            if let index = ranges.firstIndex(where: { NSLocationInRange(position, $0) })
                ?? ranges.firstIndex(where: { $0.length == 0 && position == $0.location }) {
                let block = model.blocks[index]
                let displayedLocal = position - ranges[index].location
                if let placeholder = insertedPlaceholders[index]?.first(where: {
                    displayedLocal >= $0.projectedLocal && displayedLocal < $0.projectedLocal + $0.length
                }) {
                    return placeholder.bodySourceStart
                }
                let local = originalDisplayOffset(displayedLocal, block: index)
                guard let run = model.firstRun(in: block.runRange, matching: {
                    local >= Int($0.start) && local < Int($0.start + $0.length)
                }) else { return Int(block.sourceStart) }
                return Int(block.sourceStart + run.sourceStart) + (run.sourceLength == run.length ? local - Int(run.start) : 0)
            }
            // 真正的文末插入点只在视口位于底部时保留；其余越界位置不能解释为 EOF。
            if position == view.sourceUTF16Length, atDocumentBottom() { return sourceLength }
            return nil
        }
        func displayPosition(source: Int) -> Int {
            guard let view else { return 0 }
            guard let model, source >= 0, source <= sourceLength else { return 0 }
            if source == sourceLength { return view.sourceUTF16Length }
            guard let index = model.blocks.firstIndex(where: { source < Int($0.sourceStart + $0.sourceLength) })
            else { return view.sourceUTF16Length }
            if let placeholder = insertedPlaceholders[index]?.first(where: { $0.sourceRange.contains(source) }) {
                return min(view.sourceUTF16Length, ranges[index].location + placeholder.projectedLocal)
            }
            let block = model.blocks[index], local = max(0, source - Int(block.sourceStart))
            let run = model.firstRun(in: block.runRange, matching: {
                local < Int($0.sourceStart + $0.sourceLength)
            })
            let adjustment = run.map { $0.length == $0.sourceLength ? max(0, local - Int($0.sourceStart)) : 0 } ?? 0
            let displayLocal = projectedDisplayOffset(Int(run?.start ?? 0) + adjustment, block: index)
            return min(view.sourceUTF16Length, ranges[index].location + max(0, displayLocal))
        }
        func reveal(source: Int, length: Int = 0, viewportOffset: CGFloat? = nil) {
            guard let view else { return }
            revealGeneration += 1
            #if DEBUG && HORTUS_DEBUG_INSPECTION
            let request = revealGeneration
            let inspect = AnchorInspection.isActive
            let before = inspect ? AnchorInspection.snapshot(view, document: input?.document) : [:]
            #endif
            guard model != nil, !ranges.isEmpty else {
                pendingRevealSource = source
                pendingRevealLength = length
                pendingRevealViewportOffset = viewportOffset
                #if DEBUG && HORTUS_DEBUG_INSPECTION
                if inspect {
                    var details = before
                    details["source"] = source
                    details["model_ready"] = false
                    AnchorInspection.record("reveal_pending", details)
                }
                #endif
                return
            }
            guard view.window != nil, let clip = view.enclosingScrollView?.contentView else {
                pendingRevealSource = source
                pendingRevealLength = length
                pendingRevealViewportOffset = viewportOffset
                #if DEBUG && HORTUS_DEBUG_INSPECTION
                if inspect {
                    var details = before
                    details["source"] = source
                    details["window"] = false
                    AnchorInspection.record("reveal_pending", details)
                }
                #endif
                return
            }
            pendingRevealSource = nil
            pendingRevealViewportOffset = nil
            let position = min(displayPosition(source: source), view.sourceUTF16Length)
            if let viewportOffset {
                view.revealCharacter(at: position, length: 0, alignTop: false, viewportOffset: viewportOffset)
                for _ in 0..<3 {
                    view.layoutSubtreeIfNeeded()
                    let target = view.characterLineRect(at: position, ensureLayout: true) ?? rect(at: position)
                    guard !target.isEmpty else { break }
                    let minY = view.minScrollY
                    let maxY = view.maxScrollY
                    let viewportHeight = view.effectiveVisibleRect.height
                    let clampedOffset = DiagramTextView.clampedViewportOffset(
                        viewportOffset,
                        targetHeight: target.height,
                        viewportHeight: viewportHeight
                    )
                    let desiredY = min(maxY, max(minY, target.minY - clampedOffset - view.scrollTopInset))
                    if abs(clip.bounds.origin.y - desiredY) <= 0.5 { break }
                    clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: desiredY))
                    view.enclosingScrollView?.reflectScrolledClipView(clip)
                }
            } else {
                view.revealCharacter(at: position)
                for _ in 0..<3 {
                    view.layoutSubtreeIfNeeded()
                    let target = rect(at: position)
                    let visible = view.effectiveVisibleRect
                    guard !target.isEmpty, !visible.contains(target) else { break }
                    let delta = target.minY < visible.minY
                        ? target.minY - visible.minY
                        : target.maxY - visible.maxY
                    let clampedY = min(view.maxScrollY, max(view.minScrollY, clip.bounds.origin.y + delta))
                    clip.scroll(to: CGPoint(x: clip.bounds.origin.x, y: clampedY))
                    view.enclosingScrollView?.reflectScrolledClipView(clip)
                }
            }
            if length > 0 {
                let end = min(view.sourceUTF16Length, max(position + 1, displayPosition(source: source + length)))
                if end > position { view.showFindIndicator(for: NSRange(location: position, length: end - position)) }
            }
            input?.document.updateActiveHeading(for: source)
            #if DEBUG && HORTUS_DEBUG_INSPECTION
            if inspect {
                var details = AnchorInspection.snapshot(view, document: input?.document)
                details["source"] = source
                details["display"] = position
                details["before_visible"] = before["visible"] ?? NSNull()
                details["eof_target"] = position >= view.sourceUTF16Length
                details["request"] = request
                AnchorInspection.record("reveal", details)
            }
            #endif
        }
        func revealLineRange(_ reveal: SourceLineReveal) {
            guard let view, let input else { return }
            guard model != nil, !ranges.isEmpty, view.window != nil,
                  view.enclosingScrollView?.contentView != nil else {
                pendingLineReveal = reveal
                input.document.pendingLineReveal = reveal
                return
            }
            pendingLineReveal = nil
            input.document.pendingLineReveal = nil
            let computed = SourceLineUtilities.utf16Range(for: reveal, in: source)
            #if DEBUG
            input.document.lastRevealedLineRange = computed.clampedStartLine...computed.clampedEndLine
            #endif
            input.document.sourceAnchor = computed.range.location
            input.document.sourceSelectionLength = 0
            input.document.sourceAnchorViewportOffset = nil
            let targetViewportOffset = max(60, min(160, view.effectiveVisibleRect.height * 0.25))
            self.reveal(source: computed.range.location, length: 0, viewportOffset: targetViewportOffset)
            let displayStart = min(displayPosition(source: computed.range.location), view.sourceUTF16Length)
            let sourceEnd = NSMaxRange(computed.range)
            let displayEnd = min(
                view.sourceUTF16Length,
                max(displayStart, displayPosition(source: sourceEnd))
            )
            view.flashLineHighlight(displayRange: NSRange(location: displayStart, length: max(0, displayEnd - displayStart)))
        }

        func didMoveToWindow() {
            guard let view, view.window != nil else { return }
            if model == nil, view.hasSettledContentWidth {
                refresh()
                return
            }
            if let pendingLine = pendingLineReveal ?? input?.document.pendingLineReveal {
                let request = revealGeneration
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.revealGeneration == request, self.view?.window != nil else { return }
                    self.revealLineRange(pendingLine)
                }
                return
            }
            guard pendingRevealSource != nil else { return }
            let request = revealGeneration
            DispatchQueue.main.async { [weak self] in
                guard let self, self.revealGeneration == request,
                      let source = self.pendingRevealSource, self.view?.window != nil else { return }
                self.reveal(source: source, length: self.pendingRevealLength, viewportOffset: self.pendingRevealViewportOffset)
            }
        }
        func rect(at position: Int) -> CGRect {
            guard let view, let manager = view.textLayoutManager, let content = manager.textContentManager,
                  let location = content.location(content.documentRange.location, offsetBy: position) else { return .zero }
            if let end = content.location(location, offsetBy: min(1, view.sourceUTF16Length - position)),
               let range = NSTextRange(location: location, end: end) { manager.ensureLayout(for: range) }
            guard let fragment = manager.textLayoutFragment(for: location) else { return .zero }
            return fragment.layoutFragmentFrame.offsetBy(dx: view.textContainerInset.width, dy: view.textContainerInset.height)
        }
        func visibleAnchor() -> (id: UInt64, source: Int, offset: Double)? {
            guard let view, let model, let position = visibleInsertionPosition(),
                  let index = ranges.firstIndex(where: { NSLocationInRange(position, $0) }) else { return nil }
            return (model.blocks[index].id, Int(model.blocks[index].sourceStart), rect(at: ranges[index].location).minY - view.effectiveVisibleRect.minY)
        }
        func copyMarkdown() {
            guard let view else { return }
            let selected = view.selectedRange()
            if let math = view.mathViews.first(where: { $0.item.range == selected }) {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(math.item.prepared.source, forType: .string)
                return
            }
            guard selected.length > 0, let model,
                  let first = ranges.firstIndex(where: { NSIntersectionRange($0, selected).length > 0 }),
                  let last = ranges.lastIndex(where: { NSIntersectionRange($0, selected).length > 0 }) else { return }
            // 块边界包含语法外壳，复制整个块时仍是合法 Markdown。
            let start = selected.location <= ranges[first].location ? Int(model.blocks[first].sourceStart)
                : (sourcePosition(at: selected.location) ?? Int(model.blocks[first].sourceStart))
            let end = NSMaxRange(selected) >= NSMaxRange(ranges[last]) ? Int(model.blocks[last].sourceStart + model.blocks[last].sourceLength) : sourceEnd(at: NSMaxRange(selected) - 1)
            let text = source as NSString
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text.substring(with: NSRange(location: min(start, text.length), length: max(0, min(end, text.length) - start))), forType: .string)
        }
        private func rangeIndex(containing position: Int) -> Int? {
            var low = 0, high = ranges.count
            while low < high {
                let mid = (low + high) / 2
                if NSMaxRange(ranges[mid]) <= position {
                    low = mid + 1
                } else {
                    high = mid
                }
            }
            guard low < ranges.count, NSLocationInRange(position, ranges[low]) else { return nil }
            return low
        }

        private func sourceEnd(at position: Int) -> Int {
            guard let model, let i = rangeIndex(containing: position) else { return sourceLength }
            let block = model.blocks[i]
            let displayedLocal = position - ranges[i].location
            if let placeholder = insertedPlaceholders[i]?.first(where: {
                displayedLocal >= $0.projectedLocal && displayedLocal < $0.projectedLocal + $0.length
            }) {
                return placeholder.sourceRange.upperBound
            }
            let local = originalDisplayOffset(displayedLocal, block: i)
            guard let run = model.firstRun(in: block.runRange, matching: {
                local >= Int($0.start) && local < Int($0.start + $0.length)
            }) else { return Int(block.sourceStart + block.sourceLength) }
            return Int(block.sourceStart + run.sourceStart) + (run.sourceLength == run.length ? local - Int(run.start) + 1 : Int(run.sourceLength))
        }
        private func unresolvedRanges(_ knowledge: KnowledgeMarkupInfo?) -> [Range<Int>] {
            knowledge?.links.compactMap {
                guard !$0.inDiagram, !$0.attachment, $0.resolvedPath == nil else { return nil }
                let start = Int($0.startUtf16)
                return start..<(start + Int($0.lengthUtf16))
            } ?? []
        }

        static func utf16Offset(byte: Int, in text: String) -> Int? {
            MacTextUtilities.utf16Offset(byte: byte, in: text)
        }

        func clickKnowledge(_ event: NSEvent) -> Bool {
            guard event.clickCount == 1 else { return false }
            guard let view, let input, !pending,
                  model?.revision == input.document.revision,
                  let position = view.knowledgeCharacter(at: event),
                  let sourcePos = sourcePosition(at: position) else { return false }
            let mask = SourceStyleMask(rawValue: styling.mask(at: position))
            if mask.contains(.wiki) {
                let offset = UInt64(sourcePos)
                if let link = knowledge?.links.first(where: {
                    !$0.inDiagram && offset >= $0.startUtf16 && offset < $0.startUtf16 + $0.lengthUtf16
                }) {
                    input.openLink?(link.target, link.heading)
                    return true
                }
                if input.knowledgeHandle == nil,
                   let link = extractWikiLinkAtUtf16(text: source, utf16Offset: offset) {
                    input.openLink?(link.target, link.heading)
                    return true
                }
            }
            if mask.contains(.link) {
                if let hit = extractMarkdownLinkAtUtf16(text: source, utf16Offset: UInt64(sourcePos)) {
                    input.openSourceLink?(hit.destination)
                    return true
                }
            }
            if mask.contains(.tag), let knowledge, let tag = knowledge.tags.first(where: {
                UInt64(sourcePos) >= $0.startUtf16 && UInt64(sourcePos) < $0.startUtf16 + $0.lengthUtf16
            }) {
                input.showTag?(tag.tag)
                return true
            }
            return false
        }

        func clickTask(_ event: NSEvent) -> Bool {
            guard event.clickCount == 1 else { return false }
            guard let view, let input, input.document.readOnlyReason == nil, !input.document.dirty, !pending, let model else { return false }
            let position = view.characterIndexForInsertion(at: view.convert(event.locationInWindow, from: nil))
            guard let i = ranges.firstIndex(where: { NSLocationInRange(position, $0) }) else { return false }
            let local = originalDisplayOffset(position - ranges[i].location, block: i)
            guard let run = model.firstRun(in: model.blocks[i].runRange, matching: {
                      $0.mask & 131072 != 0 && local >= Int($0.start)
                          && local < Int($0.start + $0.length)
                  }) else { return false }
            let displayRunStart = projectedDisplayOffset(Int(run.start), block: i)
            let checkRange = NSRange(location: ranges[i].location + displayRunStart, length: 1)
            let rect = view.firstRect(forCharacterRange: checkRange, actualRange: nil)
            guard let window = view.window, rect.insetBy(dx: -2, dy: -2).contains(window.convertPoint(toScreen: event.locationInWindow)) else { return false }
            let sourcePosition = Int(model.blocks[i].sourceStart + run.sourceStart) + 1
            let sourceText = source as NSString
            guard sourcePosition >= 0, sourcePosition < sourceText.length else { return false }
            let character = sourceText.substring(with: NSRange(location: sourcePosition, length: 1))
            input.document.edited(range: NSRange(location: sourcePosition, length: 1), replacement: character == " " ? "x" : " ")
            Task { await input.document.saveNow(); refresh() }
            return true
        }

        /// 判断事件是否落在双链、外链、标签、任务复选框或代码复制按钮上；双击这些区域时不切入编辑态。
        func hitsInteractiveElement(_ event: NSEvent) -> Bool {
            guard let view else { return false }
            let point = view.convert(event.locationInWindow, from: nil)
            if view.codeCopyButtons.values.contains(where: { !$0.isHidden && $0.frame.contains(point) }) {
                return true
            }
            if let position = view.knowledgeCharacter(at: event) {
                let mask = SourceStyleMask(rawValue: styling.mask(at: position))
                if mask.containsAny([.wiki, .link, .tag]) {
                    return true
                }
            }
            if let model, let window = view.window {
                let position = view.characterIndexForInsertion(at: point)
                if let i = ranges.firstIndex(where: { NSLocationInRange(position, $0) }) {
                    let local = originalDisplayOffset(position - ranges[i].location, block: i)
                    if let run = model.firstRun(in: model.blocks[i].runRange, matching: {
                        $0.mask & 131072 != 0 && local >= Int($0.start)
                            && local < Int($0.start + $0.length)
                    }) {
                        let displayRunStart = projectedDisplayOffset(Int(run.start), block: i)
                        let checkRange = NSRange(location: ranges[i].location + displayRunStart, length: 1)
                        let rect = view.firstRect(forCharacterRange: checkRange, actualRange: nil)
                        if rect.insetBy(dx: -2, dy: -2).contains(window.convertPoint(toScreen: event.locationInWindow)) {
                            return true
                        }
                    }
                }
            }
            return false
        }

        /// 二分筛选点击偏移邻近（±1 块）与当前可见视口相交的代码块索引，避免双击扫描全文触发离屏排布。
        private static func nearbyCodeBlockIndices(
            in blocks: [ReadingCodeSourceRange],
            clickOffset: Int,
            visibleRange: NSRange?
        ) -> [Int] {
            guard !blocks.isEmpty else { return [] }
            var indices: Set<Int> = []
            if let visibleRange {
                let minLoc = max(0, visibleRange.location - 256)
                let maxLoc = NSMaxRange(visibleRange) + 256
                var low = 0
                var high = blocks.count
                while low < high {
                    let mid = low + (high - low) / 2
                    if NSMaxRange(blocks[mid].displayBody) < minLoc {
                        low = mid + 1
                    } else {
                        high = mid
                    }
                }
                var idx = low
                while idx < blocks.count && blocks[idx].displayBody.location <= maxLoc {
                    indices.insert(idx)
                    idx += 1
                }
            }
            if clickOffset != NSNotFound && clickOffset >= 0 {
                var low = 0
                var high = blocks.count
                while low < high {
                    let mid = low + (high - low) / 2
                    if blocks[mid].displayBody.location < clickOffset {
                        low = mid + 1
                    } else {
                        high = mid
                    }
                }
                for candidate in max(0, low - 1)...min(blocks.count - 1, low + 1) {
                    indices.insert(candidate)
                }
            }
            return indices.sorted()
        }

        /// 阅读态统一切入编辑入口：严格校验同版快照且非异步刷新中，再携带实测视口偏移与结构化目标切换。
        @discardableResult
        func requestEditingEntry(
            sourceStart: Int,
            selectionLength: Int = 0,
            viewportOffset: CGFloat?,
            entryTarget: EditingEntryTarget = .prose
        ) -> Bool {
            guard let view, !view.isEmbedded, !view.compositionActive,
                  let input, !pending,
                  let model, model.revision == input.document.revision else { return false }
            let sourceText = source as NSString
            let limit = sourceText.length
            var clampedStart = min(max(0, sourceStart), limit)
            let clampedLength = min(max(0, selectionLength), max(0, limit - clampedStart))
            // 避免零宽光标落入 UTF-16 代理对低半部（如 emoji 中间）。
            if clampedLength == 0, clampedStart > 0, clampedStart < limit {
                let unit = sourceText.character(at: clampedStart)
                if unit >= 0xDC00 && unit <= 0xDFFF {
                    clampedStart -= 1
                }
            }
            if let openSourceEntry = input.openSourceEntry {
                openSourceEntry(clampedStart, clampedLength, viewportOffset, entryTarget)
            } else {
                input.openSource(clampedStart, clampedLength)
            }
            return true
        }

        @discardableResult
        func handleMediaDoubleClick(media: MediaView, viewportOffset: CGFloat?) -> Bool {
            guard let view,
                  let index = view.mediaViews.firstIndex(where: { $0 === media }),
                  index < view.mediaBlocks.count else { return false }
            let item = view.mediaBlocks[index]
            let sourceStart = Int(item.prepared.block.sourceStart)
            let offset = viewportOffset ?? view.viewportOffsetForRect(media.frame)
            return requestEditingEntry(
                sourceStart: sourceStart,
                selectionLength: 0,
                viewportOffset: offset,
                entryTarget: .sourceBlock
            )
        }

        @discardableResult
        func handleTableDoubleClick(media: MediaView, row: Int, column: Int, viewportOffset: CGFloat) -> Bool {
            guard let view,
                  let index = view.mediaViews.firstIndex(where: { $0 === media }),
                  index < view.mediaBlocks.count else { return false }
            let item = view.mediaBlocks[index]
            let tableRange = NSRange(
                location: Int(item.prepared.block.sourceStart),
                length: Int(item.prepared.block.sourceLength)
            )
            let rowSourceStart = Self.tableRowSourceLocation(in: source as NSString, tableRange: tableRange, row: row)
            return requestEditingEntry(
                sourceStart: rowSourceStart,
                selectionLength: 0,
                viewportOffset: viewportOffset,
                entryTarget: .tableCell(row: row, column: column)
            )
        }

        private static func tableRowSourceLocation(in source: NSString, tableRange: NSRange, row: Int) -> Int {
            guard tableRange.location >= 0, tableRange.location <= source.length else { return 0 }
            let clampedEnd = min(NSMaxRange(tableRange), source.length)
            guard row > 0 else { return tableRange.location }
            var lineStart = tableRange.location
            let targetLineIndex = row + 1 // 第 0 行表头、第 1 行分隔符、第 2 行起为数据行
            var currentLine = 0
            while currentLine < targetLineIndex && lineStart < clampedEnd {
                let line = source.lineRange(for: NSRange(location: lineStart, length: 0))
                let next = NSMaxRange(line)
                if next <= lineStart || next >= clampedEnd { break }
                lineStart = next
                currentLine += 1
            }
            return min(lineStart, max(tableRange.location, clampedEnd - 1))
        }

        func handleDoubleClick(_ event: NSEvent) -> Bool {
            guard let view, !view.isEmbedded, !view.compositionActive,
                  let input, !pending,
                  let model, model.revision == input.document.revision else { return false }
            // 双击落在链接、标签、任务复选框或复制按钮上时直接消费该事件，不切编辑也不触发文本选词。
            if hitsInteractiveElement(event) { return true }
            let point = view.convert(event.locationInWindow, from: nil)

            // 1. 顶部 Frontmatter 紧凑属性条（offset == 0 且命中 propertiesLine 区域）。
            if view.sourceUTF16Length > 0,
               (styling.mask(at: 0) & SourceStyleMask.frontmatter.rawValue) != 0 {
                let propRect = rect(at: 0)
                let stripRect = CGRect(
                    x: view.textContainerInset.width,
                    y: propRect.minY,
                    width: view.layoutContentWidth,
                    height: propRect.height
                )
                if !propRect.isEmpty, stripRect.contains(point) {
                    return requestEditingEntry(
                        sourceStart: 0,
                        selectionLength: 0,
                        viewportOffset: view.viewportOffsetForRect(propRect),
                        entryTarget: .sourceBlock
                    )
                }
            }

            // 2. 常规（非宽）行内数学公式：先查已挂载公式视图帧，再按插入点回退查附件。
            if let formulaView = view.inlineMathViews.first(where: { !$0.isHidden && $0.frame.insetBy(dx: -2, dy: -2).contains(point) }) {
                let att = formulaView.attachment
                let pos = att.item.range.location
                let offset = view.viewportOffsetForCharacter(at: pos) ?? view.viewportOffsetForRect(formulaView.frame)
                return requestEditingEntry(
                    sourceStart: Int(att.item.prepared.block.sourceStart),
                    selectionLength: 0,
                    viewportOffset: offset,
                    entryTarget: .prose
                )
            }
            let insertion = view.characterIndexForInsertion(at: point)
            if insertion != NSNotFound, let window = view.window {
                let screenPoint = window.convertPoint(toScreen: event.locationInWindow)
                for candidate in [insertion, insertion - 1] where candidate >= 0 {
                    guard let att = view.inlineMath[candidate] else { continue }
                    let charRect = view.firstRect(forCharacterRange: NSRange(location: candidate, length: 1), actualRange: nil)
                    if !charRect.isEmpty, charRect.insetBy(dx: -2, dy: -2).contains(screenPoint) {
                        let offset = view.viewportOffsetForCharacter(at: candidate)
                        return requestEditingEntry(
                            sourceStart: Int(att.item.prepared.block.sourceStart),
                            selectionLength: 0,
                            viewportOffset: offset,
                            entryTarget: .prose
                        )
                    }
                }
            }

            // 3. 代码块顶栏非按钮区：仅检测可见视口内或点击位置邻近的已排布代码块，严禁遍历全文触发 ensureLayout。
            let headerHeight = MacTypography.codeBlockHeaderHeight(fontSize: view.bodyFontSize)
            if !readingCodeSourceRanges.isEmpty,
               let manager = view.textLayoutManager,
               let content = manager.textContentManager {
                let candidateIndices = Self.nearbyCodeBlockIndices(
                    in: readingCodeSourceRanges,
                    clickOffset: view.characterIndexForInsertion(at: point),
                    visibleRange: {
                        guard let vp = manager.textViewportLayoutController.viewportRange else { return nil }
                        let start = content.offset(from: content.documentRange.location, to: vp.location)
                        let end = content.offset(from: content.documentRange.location, to: vp.endLocation)
                        return start <= end ? NSRange(location: max(0, start), length: end - max(0, start)) : nil
                    }()
                )
                for idx in candidateIndices {
                    let code = readingCodeSourceRanges[idx]
                    guard code.isFenced && code.displayBody.length > 0,
                          let loc = content.location(content.documentRange.location, offsetBy: code.displayBody.location),
                          manager.textLayoutFragment(for: loc) != nil,
                          let headerRect = view.codeBlockHeaderRect(
                              at: code.displayBody.location,
                              headerHeight: headerHeight
                          ) else { continue }
                    if headerRect.contains(point) {
                        let offset = view.viewportOffsetForCharacter(at: code.displayBody.location)
                            ?? view.viewportOffsetForRect(headerRect)
                        return requestEditingEntry(
                            sourceStart: code.sourceBody.location,
                            selectionLength: 0,
                            viewportOffset: offset,
                            entryTarget: .prose
                        )
                    }
                }
            }

            // 4. 水平分隔线（覆盖整条横线宽度的任意落点）。
            if let manager = view.textLayoutManager, let content = manager.textContentManager {
                let containerPoint = CGPoint(
                    x: max(0, point.x - view.textContainerInset.width),
                    y: max(0, point.y - view.textContainerInset.height)
                )
                if let fragment = manager.textLayoutFragment(for: containerPoint) as? NoteLayoutFragment,
                   SourceStyleMask(rawValue: fragment.sourceMask).contains(.rule) {
                    let fragOffset = content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location)
                    if let sourceOffset = sourcePosition(at: fragOffset) {
                        let fragRect = fragment.layoutFragmentFrame.offsetBy(
                            dx: view.textContainerInset.width,
                            dy: view.textContainerInset.height
                        )
                        return requestEditingEntry(
                            sourceStart: sourceOffset,
                            selectionLength: 0,
                            viewportOffset: view.viewportOffsetForRect(fragRect),
                            entryTarget: .sourceBlock
                        )
                    }
                }
            }

            guard insertion != NSNotFound, insertion >= 0, insertion <= view.sourceUTF16Length else { return false }

            // 5. 代码块正文区域：围栏代码块严格钳制在开围栏行之后、闭围栏行之前，绝不退回裸露围栏源码。
            if let code = matchingCodeSourceRange(for: insertion, point: point, in: view) {
                let displayEnd = NSMaxRange(code.displayBody)
                let clampedDisplay: Int
                let mappedSource: Int
                if insertion >= displayEnd, displayEnd > code.displayBody.location {
                    clampedDisplay = displayEnd - 1
                    mappedSource = sourceEnd(at: clampedDisplay)
                } else {
                    clampedDisplay = min(max(insertion, code.displayBody.location), max(code.displayBody.location, displayEnd - 1))
                    mappedSource = sourcePosition(at: clampedDisplay) ?? code.sourceBody.location
                }
                let finalSource: Int
                if code.isFenced {
                    if code.sourceBody.length > 0 {
                        let maxInside = max(code.sourceBody.location, NSMaxRange(code.sourceBody) - 1)
                        finalSource = min(max(mappedSource, code.sourceBody.location), maxInside)
                    } else {
                        finalSource = code.sourceBody.location
                    }
                } else {
                    finalSource = mappedSource
                }
                let offset = view.viewportOffsetForCharacter(at: clampedDisplay)
                    ?? view.viewportOffsetForRect(rect(at: clampedDisplay))
                return requestEditingEntry(
                    sourceStart: finalSource,
                    selectionLength: 0,
                    viewportOffset: offset,
                    entryTarget: .prose
                )
            }

            // 6. 普通正文 / 标题 / 列表 / 引用 / Callout。
            let resolvedSource: Int?
            if let direct = sourcePosition(at: insertion) {
                resolvedSource = direct
            } else if insertion == view.sourceUTF16Length, view.sourceUTF16Length > 0 {
                resolvedSource = sourceLength
            } else {
                resolvedSource = nil
            }
            guard let sourceOffset = resolvedSource else { return false }
            let probePos = min(insertion, max(0, view.sourceUTF16Length - 1))
            let isRule = view.sourceUTF16Length > 0 && SourceStyleMask(rawValue: styling.mask(at: probePos)).contains(.rule)
            let offset = view.viewportOffsetForCharacter(at: insertion)
                ?? (insertion > 0 ? view.viewportOffsetForCharacter(at: insertion - 1) : nil)
            return requestEditingEntry(
                sourceStart: sourceOffset,
                selectionLength: 0,
                viewportOffset: offset,
                entryTarget: isRule ? .sourceBlock : .prose
            )
        }

        private func matchingCodeSourceRange(for insertion: Int, point: CGPoint, in view: DiagramTextView) -> ReadingCodeSourceRange? {
            if let direct = readingCodeSourceRanges.first(where: { NSLocationInRange(insertion, $0.displayBody) }) {
                return direct
            }
            // 点击在代码块末行末尾换行处时，校验垂直坐标仍落在该代码块卡片内再归属。
            if insertion > 0,
               let trailing = readingCodeSourceRanges.first(where: { NSMaxRange($0.displayBody) == insertion }) {
                let firstRect = rect(at: trailing.displayBody.location)
                let lastPos = max(trailing.displayBody.location, NSMaxRange(trailing.displayBody) - 1)
                let lastRect = rect(at: lastPos)
                if firstRect.height > 0, lastRect.height > 0,
                   point.y >= firstRect.minY - 1, point.y <= lastRect.maxY + 1 {
                    return trailing
                }
            }
            return nil
        }
        func textLayoutManager(_ manager: NSTextLayoutManager, textLayoutFragmentFor location: any NSTextLocation, in element: NSTextElement) -> NSTextLayoutFragment {
            let fragment = NoteLayoutFragment(textElement: element, range: nil)
            if let content = manager.textContentManager { view?.configure(fragment, at: content.offset(from: content.documentRange.location, to: location)) }
            return fragment
        }
    }
}

private extension Array where Element == Range<Int> {
    func firstIndex(endingAfter position: Int) -> Int? {
        var low = 0, high = count
        while low < high {
            let mid = low + (high - low) / 2
            if self[mid].upperBound <= position { low = mid + 1 }
            else { high = mid }
        }
        return low < count ? low : nil
    }
}
