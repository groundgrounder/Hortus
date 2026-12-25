import AppKit
import HortusCore
import HortusApple

/// 阅读态切入编辑态时的结构化落点意图（消费后立即清空）。
enum EditingEntryTarget: Equatable, Sendable {
    /// 正文、标题、列表、引用、Callout、行内公式、代码块正文精准落点。
    case prose
    /// 切入编辑态后直达可视化表格原位格内编辑对应单元格。
    case tableCell(row: Int, column: Int)
    /// 块级公式、图片、Mermaid、嵌入笔记、Frontmatter、分隔线展开定位。
    case sourceBlock
}

@Observable @MainActor
final class NoteDocument {
    let diagramIdentity = UUID().uuidString
    let io: DocumentIO
    let isStandalone: Bool
    /// 轻量编辑模式下的显示路径（保留原始符号链接名与后缀）；文件夹模式下为 `nil`。
    let standaloneDisplayPath: String?
    /// 来自 Rust 会话的权威文件类别；符号链接换靶刷新后同步更新。
    var fileKind: FileKind
    /// 来自 Rust 会话的规范磁盘路径与规范父目录。
    var canonicalPath: String
    var parentDir: String
    var isMarkdown: Bool { fileKind == .markdown }
    var isMermaid: Bool { fileKind == .mermaid }
    var isPlainText: Bool { fileKind == .plainText }
    /// 纯文本词法高亮语言：轻量模式优先显示路径扩展名，再回退规范路径扩展名。
    var plainTextSyntaxLanguage: String? {
        guard fileKind == .plainText else { return nil }
        if isStandalone {
            return HortusFile.standaloneSyntaxLanguage(for: standaloneDisplayPath ?? canonicalPath,
                                                       canonicalPath: canonicalPath)
        }
        return HortusFile.syntaxLanguage(for: io.url.path)
    }
    // 只在打开、外部载入和恢复时改变；日常输入保留在原生存储与 Rust 镜像中。
    var text: String
    private(set) var textRevision: UInt64
    var revision: UInt64 { didSet { if revision != oldValue { scheduleOutline() } } }
    var headings: [DocumentHeading] = []
    var activeHeadingStart: Int?
    var outlineRevision: UInt64?
    @ObservationIgnored var outlineReadyAt = 0.0
    @ObservationIgnored var outlineDisplayedAt = 0.0
    @ObservationIgnored var outlineMilliseconds = 0.0
    var dirty: Bool
    /// 最新正文是否已安全落盘（笔记文件或恢复稿）。
    var persistence: DocumentPersistence
    var readOnlyReason: String? { didSet { if readOnlyReason != oldValue { syncFormatToolbarLocks() } } }
    var issue: DocumentIssue { didSet { if issue != oldValue { syncFormatToolbarLocks() } } }
    var message: String
    var saveMilliseconds = 0.0
    var reading = true
    /// 按标签页独立的类 Typora 源码模式开关（Markdown 笔记默认关闭；仅内存中随标签页保留）。
    var sourceMode = false
    /// 每篇文档独立的底部格式工具栏状态（切换标签页不跨文档串态）。
    let formatToolbarState = FormatToolbarState()
    /// 外部锁定态（如批量重命名或单文件关闭准备期），同步映射到工具栏禁用态。
    @ObservationIgnored var externalFormatLocked = false {
        didSet { if externalFormatLocked != oldValue { syncFormatToolbarLocks() } }
    }
    /// 当前正文视图是否已排版出可进入专注模式的图块；视图安装、更新和卸载时同步。
    var hasPreparedDiagrams = false {
        didSet { if hasPreparedDiagrams != oldValue { onDiagramAvailabilityChange?() } }
    }
    var sourceAnchor = 0
    var sourceSelectionLength = 0
    /// 阅读↔编辑模式切换时保留目标行相对视口顶部的垂直偏移（仅当目标行原在可视区内时写入，消费后即清空）。
    var sourceAnchorViewportOffset: CGFloat?
    /// 阅读态双击切入编辑态时的待激活落点目标（消费后立即清空）。
    var pendingEditingEntryTarget: EditingEntryTarget?
    /// 源码行号跳转后待消费的行高亮定位请求（异步加载或视图挂载就绪后自动落位并清空，绝不置脏）。
    var pendingLineReveal: SourceLineReveal?
    #if DEBUG
    /// 最近一次行号跳转实际钳位后的 1-based 行区间（只读观测，绝不置脏）。
    var lastRevealedLineRange: ClosedRange<Int>?
    #endif
    var marked = false
    var knowledgeRenameLocked = false { didSet { if knowledgeRenameLocked != oldValue { syncFormatToolbarLocks() } } }
    @ObservationIgnored private var completingLink = false
    @ObservationIgnored weak var viewOwner: AnyObject?
    /// 当前挂载这篇文档的正文视图；由视图协调器在挂载时登记，生产代码不遍历窗口。
    @ObservationIgnored var mountedTextView: DiagramTextView? {
        let view = (viewOwner as? NoteText.EditorCoordinator)?.view
            ?? (viewOwner as? ReadingText.Coordinator)?.view
        guard let view, view.representedDocument == ObjectIdentifier(self) else { return nil }
        return view
    }
    @ObservationIgnored var transferredEditor: NoteText.Surface?
    @ObservationIgnored var refreshStartedAt = 0.0
    @ObservationIgnored var refreshIOMilliseconds = 0.0
    @ObservationIgnored var externalAcceptMilliseconds = 0.0
    @ObservationIgnored var onReload: ((String) -> Void)?
    @ObservationIgnored var onClosing: (() -> Void)?
    @ObservationIgnored var onStateChange: (() -> Void)?
    /// 轻量窗的路径、文件类别和保存状态同步独立于正文视图的状态回调。
    @ObservationIgnored var onMetadataChange: (() -> Void)?
    @ObservationIgnored var onDiagramAvailabilityChange: (() -> Void)?
    @ObservationIgnored var onSaved: (() -> Void)?
    @ObservationIgnored var onOutlineReady: (() -> Void)?
    @ObservationIgnored var onCopy: ((String) -> Void)?
    @ObservationIgnored private var autoSave: Task<Void, Never>?
    @ObservationIgnored private var outlineTask: Task<Void, Never>?
    @ObservationIgnored var initialSourceStyles: Task<StyleBatch, Error>?
    @ObservationIgnored private var refreshing = false
    @ObservationIgnored private var refreshAgain = false
    @ObservationIgnored private var closed = false

    init(io: DocumentIO, initial: DocumentUpdate, prepareSourceStyles: Bool = false, standaloneDisplayPath: String? = nil) {
        self.io = io
        self.isStandalone = io.session.isStandalone()
        self.standaloneDisplayPath = standaloneDisplayPath
        self.fileKind = io.session.fileKind()
        self.canonicalPath = io.session.canonicalPath()
        self.parentDir = io.session.parentDir()
        text = initial.text ?? ""; revision = initial.revision; textRevision = initial.revision
        dirty = initial.dirty; persistence = initial.persistence; readOnlyReason = initial.readOnlyReason
        issue = initial.issue; message = initial.message
        // 已确定以编辑模式打开时，先启动样式分析，与原生视图创建重叠。
        if prepareSourceStyles { initialSourceStyles = SourceStyling.request(io, since: .max, force: true) }
        syncFormatToolbarLocks()
        scheduleOutline(delay: .zero)
    }

    private(set) var isClosingTab = false

    func setClosingTab(_ closing: Bool) {
        guard closing != isClosingTab, !closed else { return }
        if closing {
            mountedTextView?.finishComposition()
            _ = commitPendingTableDraft(finishComposition: true)
        }
        isClosingTab = closing
        syncFormatToolbarLocks()
        onStateChange?()
    }

    func syncFormatToolbarLocks() {
        formatToolbarState.update(
            isReadOnlyOrLocked: isClosingTab || readOnlyReason != nil || issue == .recovery || knowledgeRenameLocked || externalFormatLocked
        )
    }
    /// 输入只重置一次性防抖任务；解析与 FFI 都在文档原有队列上运行。
    private func scheduleOutline(delay: Duration = .milliseconds(120)) {
        outlineTask?.cancel()
        guard !closed else { return }
        let io = io, expected = revision
        outlineTask = Task { [weak self] in
            do {
                if delay != .zero { try await Task.sleep(for: delay) }
                let value = try await io.perform { session in
                    let start = ProcessInfo.processInfo.systemUptime
                    return (try session.outline(), (ProcessInfo.processInfo.systemUptime - start) * 1000)
                }
                guard !Task.isCancelled, let self, !closed, revision == expected, value.0.revision == expected else { return }
                headings = value.0.headings; outlineRevision = expected
                if let current = activeHeadingStart, !headings.contains(where: { Int($0.start) == current }) {
                    activeHeadingStart = headings.first.map { Int($0.start) }
                } else if activeHeadingStart == nil {
                    activeHeadingStart = headings.first.map { Int($0.start) }
                }
                outlineMilliseconds = value.1; outlineReadyAt = ProcessInfo.processInfo.systemUptime
                onOutlineReady?()
            } catch {}
        }
    }

    /// 根据当前视口顶部或光标对应的源码偏移更新大纲活跃小节。
    func updateActiveHeading(for sourceOffset: Int) {
        guard !headings.isEmpty else {
            if activeHeadingStart != nil { activeHeadingStart = nil }
            return
        }
        var active = Int(headings[0].start)
        for heading in headings {
            if Int(heading.start) <= sourceOffset {
                active = Int(heading.start)
            } else {
                break
            }
        }
        if activeHeadingStart != active {
            activeHeadingStart = active
        }
    }
    /// 阅读视图拿到的权威正文与当前修订对齐时回填镜像，供复制源码与任务点击使用。
    func adoptReadingText(_ text: String, revision: UInt64) {
        guard revision == self.revision else { return }
        if self.text != text { self.text = text }
        textRevision = revision
    }
    func edited(range: NSRange, replacement: String) {
        revision += 1
        if !dirty { dirty = true }
        io.edit(range: range, replacement: replacement) { [weak self] error in
            Task { @MainActor in self?.message = "document.save_failed"; self?.issue = .saveFailed }
        }
        scheduleSave()
    }
    func compositionChanged(_ marked: Bool) {
        self.marked = marked
        formatToolbarState.update(isComposing: marked)
        if marked { autoSave?.cancel() }
        else { scheduleSave(); if refreshAgain { refresh() } }
    }
    func linkCompletionChanged(_ active: Bool) {
        guard completingLink != active else { return }
        completingLink = active
        if active { autoSave?.cancel() }
        else { scheduleSave() }
    }

    private func scheduleSave(delay: Duration = .seconds(1)) {
        autoSave?.cancel()
        guard dirty, !marked, !completingLink, !closed else { return }
        autoSave = Task { [weak self] in
            do { try await Task.sleep(for: delay) } catch { return }
            await self?.saveNow()
        }
    }
    func saveNow(_ choice: SaveChoice = .normal) async {
        autoSave?.cancel()
        guard !marked, dirty || issue == .missing else { return }
        do {
            let update = try await io.save(choice)
            if isStandalone { syncStandaloneMetadata() }
            apply(update)
            if update.issue == .none && !update.dirty { onSaved?() }
            if issue == .saveFailed { scheduleSave(delay: .seconds(2)) }
        } catch { message = "document.save_failed"; issue = .saveFailed; scheduleSave(delay: .seconds(2)) }
    }
    /// 当前挂载编辑视图的表格格内是否存在未提交草稿或组合态输入。
    var hasUncommittedTableDraft: Bool {
        mountedTextView?.tableEditor.hasUncommittedDraft == true
    }
    /// 在保存、关闭、切态或外部热刷新前将活动单元格草稿安全提交到文档存储与串行队列。
    @discardableResult
    func commitPendingTableDraft(finishComposition: Bool = true) -> Bool {
        mountedTextView?.tableEditor.commitDraftBeforePersistence(finishComposition: finishComposition) ?? false
    }
    func refresh() {
        guard !closed else { return }
        if marked || refreshing { refreshAgain = true; return }
        refreshing = true; refreshAgain = false
        refreshStartedAt = ProcessInfo.processInfo.systemUptime
        let io = io
        // 只读取外部版本并提议；接受在 MainActor 确认没有新输入和组合后由 apply 排队。
        io.submit({ session in
            let update = try session.refresh()
            if session.isStandalone() {
                io.syncStandaloneURLOnQueue()
                return (update, Optional((session.fileKind(), session.canonicalPath(), session.parentDir())))
            }
            return (update, nil)
        }, completion: { [weak self] result in
            guard let self, !self.closed else { return }
            switch result {
            case .success(let (update, metadata)):
                refreshIOMilliseconds = (ProcessInfo.processInfo.systemUptime - refreshStartedAt) * 1000
                if let (kind, canonical, parent) = metadata {
                    applyStandaloneMetadata(kind: kind, canonicalPath: canonical, parentDir: parent)
                }
                apply(update, external: true, preserveTableDraft: true)
            case .failure:
                message = "document.save_failed"; issue = .saveFailed
            }
            refreshing = false
            if refreshAgain, !marked, !closed { refresh() }
        })
    }
    func useDisk() async {
        autoSave?.cancel()
        guard !marked else { return }
        do {
            let io = io
            let (update, metadata) = try await io.perform { session -> (DocumentUpdate, (FileKind, String, String)?) in
                let update = try session.useDisk()
                if session.isStandalone() {
                    io.syncStandaloneURLOnQueue()
                    return (update, (session.fileKind(), session.canonicalPath(), session.parentDir()))
                }
                return (update, nil)
            }
            if let (kind, canonical, parent) = metadata {
                applyStandaloneMetadata(kind: kind, canonicalPath: canonical, parentDir: parent)
            }
            if update.revision != revision { refresh(); return }
            apply(update, external: true)
        } catch { message = "document.save_failed"; issue = .saveFailed }
    }
    private func syncStandaloneMetadata() {
        applyStandaloneMetadata(kind: io.session.fileKind(),
                                canonicalPath: io.session.canonicalPath(),
                                parentDir: io.session.parentDir())
    }
    private func applyStandaloneMetadata(kind: FileKind, canonicalPath: String, parentDir: String) {
        guard fileKind != kind || self.canonicalPath != canonicalPath || self.parentDir != parentDir else { return }
        fileKind = kind
        self.canonicalPath = canonicalPath
        self.parentDir = parentDir
        onMetadataChange?()
    }

    /// 重命名后的路径迁移：正文、未保存状态与恢复稿保留，保存直达新路径。
    func relocate(root: String, to newPath: String) async {
        do {
            let update = try await io.performSelf { try $0.relocateOnQueue(root: root, newPath: newPath) }
            fileKind = io.session.fileKind()
            canonicalPath = io.session.canonicalPath()
            parentDir = io.session.parentDir()
            apply(update)
            scheduleOutline(delay: .zero)
        } catch { message = "document.save_failed"; issue = .saveFailed }
    }
    func recover(_ restore: Bool) async {
        guard !marked else { return }
        do {
            let update = try await io.perform { try $0.recover(restore: restore) }
            apply(update)
            if restore { scheduleSave() }
            // 丢弃草稿后载入磁盘上的最新正文；若磁盘已删除，刷新会进入 Missing。
            else { refresh() }
        } catch { message = "document.save_failed" }
    }
    func checkpoint() async {
        do { try await io.perform { try $0.checkpoint() } }
        catch { message = "document.save_failed"; issue = .saveFailed }
    }
    #if DEBUG
    @ObservationIgnored var afterCloseIO: (() async -> Void)?
    #endif

    /// 关闭与退出前的持久化。不先置为 closed：返回 `.unsaved` 时文档必须继续自动保存、可编辑。
    func prepareToClose() async -> DocumentPersistence {
        while true {
            _ = commitPendingTableDraft(finishComposition: true)
            let startRevision = revision
            let update = await io.prepareForClose(noteWrite: !marked)
            #if DEBUG
            await afterCloseIO?()
            #endif
            // 等待文档队列时可能收到最后一次原生编辑。旧快照不能覆盖新正文或放行关闭。
            guard revision == startRevision else { continue }
            guard update.revision == startRevision else { return .unsaved }
            if isStandalone { syncStandaloneMetadata() }
            apply(update)
            if revision != startRevision { continue }
            if update.persistence == .unsaved, dirty, !marked { scheduleSave(delay: .seconds(2)) }
            return update.persistence
        }
    }
    /// 用户明确选择放弃后：停止自动保存并删除该文档的恢复稿，不留垃圾。
    func abandon() {
        stopForShutdown()
        let session = io.session
        io.queue.async { _ = try? session.recover(restore: false) }
    }
    func stopForShutdown() {
        closed = true; autoSave?.cancel(); outlineTask?.cancel()
        initialSourceStyles?.cancel(); initialSourceStyles = nil; onClosing?()
        transferredEditor?.dispose(); transferredEditor = nil
    }
    private func apply(_ update: DocumentUpdate, external: Bool = false, preserveTableDraft: Bool = false) {
        saveMilliseconds = Double(update.saveMicros) / 1000
        persistence = update.persistence
        guard let text = update.text else {
            // 权限独立于正文版本：即使刷新后又有输入使修订号过时，也要采用最新只读状态。
            readOnlyReason = update.readOnlyReason
            if update.revision == revision { dirty = update.dirty }
            if update.issue != .none || update.revision == revision {
                issue = update.issue; message = update.message
            }
            onStateChange?()
            onMetadataChange?()
            return
        }
        if external || update.copyPath != nil {
            readOnlyReason = update.readOnlyReason
            // 外部热刷新到达时若表格格内仍有未提交草稿，先将其安全落入会话并重走正常冲突保护，
            // 绝不静默 tearDown() 丢弃用户输入。
            if preserveTableDraft && hasUncommittedTableDraft {
                _ = commitPendingTableDraft(finishComposition: false)
                if hasUncommittedTableDraft {
                    refreshAgain = true
                    return
                }
                refresh()
                return
            }
            guard update.revision == revision, !marked else { refresh(); return }
            let expected = revision
            let io = io
            // 主线程确认没有新输入后，先入队接受，再允许后续编辑进入队列。
            io.queue.async { [weak self] in
                do {
                    let started = ProcessInfo.processInfo.systemUptime
                    var accepted = try io.session.acceptExternal(revision: expected)
                    let elapsed = (ProcessInfo.processInfo.systemUptime - started) * 1000
                    accepted.text = nil
                    let status = accepted
                    Task { @MainActor in
                        self?.externalAcceptMilliseconds = elapsed
                        self?.apply(status)
                    }
                } catch {
                    Task { @MainActor in self?.issue = .saveFailed; self?.message = "document.save_failed" }
                }
            }
            revision += 1; dirty = false; issue = .none; message = ""
        } else {
            revision = update.revision; dirty = update.dirty; readOnlyReason = update.readOnlyReason
            issue = update.issue; message = update.message
        }
        self.text = text
        textRevision = revision
        onReload?(text)
        if let copy = update.copyPath { onCopy?(copy) }
        onStateChange?()
        onMetadataChange?()
    }
}
