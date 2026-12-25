import AppKit
import SwiftUI
import Darwin
import HortusCore

struct VaultState: Codable, Identifiable, Sendable {
    var path: String
    var tabs: [String]
    var selected: String?
    var views: [String: String]?
    var visible: [String: Bool]?
    var id: String { path }
}

struct NoteTab: Identifiable {
    var path: String
    var document: NoteDocument?
    @MainActor var text: String { document?.text ?? "" }
    var loading = true
    var error: String?
    var id: String { path }
    var title: String { URL(fileURLWithPath: path).lastPathComponent }
}

/// 未持久化文档的原生提示决策；测试注入回调代替真实弹窗。
enum UnsavedDecision {
    case retry
    case discard
    case cancel
}

enum ActiveTasksCloseAction: Equatable {
    case terminalTab
    case close
    case quit
}

struct ActiveTasksSummary: Equatable {
    var activeAgents: Int = 0
    var activeTerminals: Int = 0

    var isEmpty: Bool { activeAgents == 0 && activeTerminals == 0 }

    @MainActor
    func makeAlert(for action: ActiveTasksCloseAction) -> NSAlert {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = action == .terminalTab
            ? L10n.string("A terminal task is still running")
            : L10n.string("Tasks are still running")
        alert.informativeText = message(for: action)
        let cancel = alert.addButton(withTitle: L10n.string("Cancel"))
        cancel.keyEquivalent = "\r"
        let confirm = alert.addButton(withTitle: action == .quit ? L10n.string("Quit Anyway") : L10n.string("Close Anyway"))
        confirm.hasDestructiveAction = true
        return alert
    }

    @MainActor
    private func message(for action: ActiveTasksCloseAction) -> String {
        switch (action, activeAgents > 0, activeTerminals > 0) {
        case (.terminalTab, _, _):
            L10n.string("Closing this tab will immediately stop the running command.")
        case (.quit, true, true):
            L10n.string("Quitting now will immediately stop active Agent conversations and running terminal commands.")
        case (.quit, true, false):
            L10n.string("Quitting now will immediately stop active Agent conversations.")
        case (.quit, false, _):
            L10n.string("Quitting now will immediately stop running terminal commands.")
        case (.close, true, true):
            L10n.string("Closing now will immediately stop active Agent conversations and running terminal commands.")
        case (.close, true, false):
            L10n.string("Closing now will immediately stop active Agent conversations.")
        case (.close, false, _):
            L10n.string("Closing now will immediately stop running terminal commands.")
        }
    }
}

/// 多份文档的关闭结果只在主线程使用；批量准备时由队列写入。
private final class UnsavedNotes: @unchecked Sendable {
    private let lock = NSLock()
    private var paths: [String] = []
    func append(_ path: String) {
        lock.lock(); defer { lock.unlock() }
        paths.append(path)
    }
    var values: [String] {
        lock.lock(); defer { lock.unlock() }
        return paths
    }
}

/// 主线程仅维护界面状态；文件、配置和绑定初始化在后台执行。
@Observable @MainActor
final class Workspace {
    @ObservationIgnored let diagrams = DiagramService()
    #if DEBUG
    @ObservationIgnored var shutdownDelayForInspection = 0.0
    #endif
    /// 测试注入的未保存提示；生产环境使用原生 NSAlert。
    @ObservationIgnored var promptUnsaved: (([String], Bool) -> UnsavedDecision)?
    @ObservationIgnored var promptActiveTasks: ((ActiveTasksSummary, ActiveTasksCloseAction) -> Bool)?
    @ObservationIgnored private var closingFolder = false
    @ObservationIgnored private var closingTerminals: Set<UUID> = []
    /// 测试注入的移到废纸篓确认；生产环境使用原生 NSAlert。
    #if DEBUG
    @ObservationIgnored var inspectRenameLinks: ((RenameLinkPlanInfo) -> RenameLinkChoice)?
    #endif
    @ObservationIgnored var promptTrash: (([String], String) -> Bool)?
    /// 测试注入的系统废纸篓移动；生产代码使用 FileManager。
    @ObservationIgnored var moveToTrash: (@Sendable (URL) throws -> URL?)?
    @ObservationIgnored var noteOpenStartedAt = 0.0
    @ObservationIgnored var noteOpenPhases: [String: Double] = [:]
    var diagramCore: WorkspaceCore? { core }
    let id = UUID()
    weak var application: ApplicationWorkspace?
    var context: VaultContext?
    var root: String? { context?.root }
    /// 当前标签的 shell PID；走布局选中的终端。
    var terminalPid: pid_t { terminals.currentSession?.activeShellPid ?? 0 }
    var currentTerminalTab: TerminalTab? { terminals.current }
    var currentTerminalSession: TerminalSession? { terminals.currentSession }
    private var fixtureEntries: [String: TreeEntry] = [:]
    var entries: [String: TreeEntry] {
        get { context?.entries ?? fixtureEntries }
        set { fixtureEntries = newValue }
    }
    var treeVersion: Int { context?.treeVersion ?? 0 }
    var panes: [NotePane] = [NotePane()]
    var focusedPaneID: UUID
    /// 同窗标签拖拽过程中的实时落点状态（供标签轨高亮与右缘虚线拆栏浮层响应）。
    var activeTabDropTarget: TabDropTarget?
    /// 窗口持久化键（与 `WindowRecord.id` 动态同步，避免复用 `initial` 时错位）。
    @ObservationIgnored var panePersistenceID: String
    /// 注入式偏好存储（测试隔离与重启恢复复用 `ApplicationWorkspace.userDefaults`）。
    @ObservationIgnored private(set) var userDefaults: UserDefaults
    /// 由 `NoteSplitViewController` 注入的实时可用分栏总宽回调。
    @ObservationIgnored var liveAvailableSplitWidth: (() -> CGFloat)?
    @ObservationIgnored private var syncingPaneState = false
    @ObservationIgnored private var restoringPaneState = false
    var tabs: [NoteTab] = [] {
        didSet {
            guard !syncingPaneState, oldValue.map(\.path) != tabs.map(\.path) else { return }
            reconcilePanesFromTabs()
        }
    }
    var selected: String? {
        didSet {
            guard !syncingPaneState, oldValue != selected else { return }
            reconcilePanesFromSelected()
        }
    }
    var recent: [VaultState] { application?.recent ?? [] }
    var agentProfiles: [StructuredAgentProfileInfo] { application?.agentProfiles ?? [] }
    var apiAgentProfiles: [ApiAgentProfileInfo] { application?.apiAgentProfiles ?? [] }
    var agentDefaultProfile: String? { application?.agentDefaultProfile }
    var scanning: Bool { context?.scanning ?? false }
    var opening = false
    var error: String?
    let terminals = TerminalController()
    let changes = ChangesModel()
    let agentPanel: AgentPanelModel
    var fontSize = 15.0 {
        didSet { if fontSize != oldValue { terminals.update(fontSize: fontSize, terminalFont: terminalFont) } }
    }
    var bodyFont: String?
    var codeFont: String?
    var terminalFont: String? {
        didSet { if terminalFont != oldValue { terminals.update(fontSize: fontSize, terminalFont: terminalFont) } }
    }
    var defaultView = "reading"
    var scanMicros: UInt64 { context?.scanMicros ?? 0 }
    var searchIndexReadyMilliseconds: Double? { context?.searchIndexReadyMilliseconds }
    var searchIndexPeakRSSDeltaBytes: Int64? { context?.searchIndexPeakRSSDeltaBytes }
    var restoredViews: [String: String] = [:]
    /// 文件树中的文件夹选中（新建文件夹后展示；打开笔记时清空回到标签选中）。
    var folderSelection: String?
    /// 新建笔记直接进入编辑视图的待处理路径。
    @ObservationIgnored var pendingEditingPaths: Set<String> = []
    var firstDrawMilliseconds: Double?
    var scanDisplayMilliseconds: Double?
    var quickOpenVisible = false
    var quickOpenQuery = ""
    var quickOpenResults: [QuickOpenHit] = []
    var quickOpenSelection = 0
    var searchQuery = ""
    var searchFocusRequest = 0
    var searchResults: [SearchResult] = []
    var searchLoading = false
    var tagFilter = ""
    var selectedTag: String?
    var knowledgeMessage: String?
    @ObservationIgnored private var knowledgeNavigation: Task<Void, Never>?
    @ObservationIgnored private var knowledgeMessageTask: Task<Void, Never>?
    @ObservationIgnored private var pendingLinkHeading: (path: String, heading: String)?
    @ObservationIgnored private var pendingLineReveals: [String: SourceLineReveal] = [:]
    @ObservationIgnored var core: WorkspaceCore?
    @ObservationIgnored private var epoch = UUID()
    @ObservationIgnored private var loads: [String: UUID] = [:]
    @ObservationIgnored private var loadTasks: [String: Task<Void, Never>] = [:]
    @ObservationIgnored private(set) var releasing = false
    @ObservationIgnored private var openedAt = ContinuousClock.now
    private(set) var layout: Layout?
    @ObservationIgnored private let saves = DispatchQueue(label: "app.hortus.state")
    @ObservationIgnored private var quickOpenTask: Task<Void, Never>?
    @ObservationIgnored private var searchTask: Task<Void, Never>?
    @ObservationIgnored private var searchCancellation: SearchCancellation?
    @ObservationIgnored private var quickOpenMarked = false
    @ObservationIgnored private var searchMarked = false
    @ObservationIgnored private var pendingSearchReveals: [String: (start: Int, length: Int)] = [:]

    init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
        let initialPane = NotePane()
        panes = [initialPane]
        focusedPaneID = initialPane.id
        panePersistenceID = id.uuidString
        agentPanel = AgentPanelModel(userDefaults: userDefaults)
        terminals.workspace = self
        changes.workspace = self
        agentPanel.workspace = self
    }

    /// 当前窗口最近使用的原生 Agent 会话，使改动面板直接命中本次会话。
    var currentAgentSessionID: String? {
        agentPanel.currentSessionID
    }

    var activeTasks: ActiveTasksSummary {
        ActiveTasksSummary(activeAgents: agentPanel.hasActiveTurn ? 1 : 0,
                           activeTerminals: terminals.activeForegroundTaskCount)
    }

    func confirmActiveTasks(_ summary: ActiveTasksSummary, action: ActiveTasksCloseAction) -> Bool {
        if summary.isEmpty || application?.skipsActiveTaskPrompts == true { return true }
        if let promptActiveTasks { return promptActiveTasks(summary, action) }
        return summary.makeAlert(for: action).runModal() == .alertSecondButtonReturn
    }

    var current: NoteTab? { tabs.first { $0.path == selected } }
    var isMultiPane: Bool { panes.count > 1 }
    var currentSplitAvailableWidth: CGFloat {
        if let measured = liveAvailableSplitWidth?(), measured > 0 {
            return measured
        }
        return .infinity
    }
    var title: String { current?.title ?? root.map { URL(fileURLWithPath: $0).lastPathComponent } ?? "Hortus" }
    private var vault: VaultHandle? { context?.handle }

    func pane(id: UUID) -> NotePane? {
        panes.first { $0.id == id }
    }

    func pane(containing path: String) -> NotePane? {
        panes.first { $0.tabPaths.contains(path) }
    }

    func tabs(in paneID: UUID) -> [NoteTab] {
        guard let pane = pane(id: paneID) else { return [] }
        let byPath = Dictionary(uniqueKeysWithValues: tabs.map { ($0.path, $0) })
        return pane.tabPaths.compactMap { byPath[$0] }
    }

    func current(for paneID: UUID) -> NoteTab? {
        guard let pane = pane(id: paneID), let path = pane.selected ?? pane.tabPaths.first else { return nil }
        return tabs.first { $0.path == path }
    }

    func configure(application: ApplicationWorkspace, core: WorkspaceCore, layout: Layout) {
        self.application = application
        self.core = core
        self.layout = layout
        self.userDefaults = application.userDefaults
        fontSize = application.fontSize
        bodyFont = application.bodyFont
        codeFont = application.codeFont
        terminalFont = application.terminalFont
        defaultView = application.defaultView
        agentPanel.setUserDefaults(application.userDefaults)
        agentPanel.apiSecrets = application.agentApiSecrets
        agentPanel.syncProfiles(application.agentProfiles, apiProfiles: application.apiAgentProfiles,
                                defaultProfile: application.agentDefaultProfile)
    }

    /// 设置保存后的即时传播：字号、正文字体、代码字体与终端字体立即作用于此窗口，默认视图只影响后续打开的笔记。
    func applySettings(fontSize: Double, defaultView: String, bodyFont: String?, codeFont: String?, terminalFont: String?) {
        self.fontSize = fontSize
        self.bodyFont = bodyFont
        self.codeFont = codeFont
        self.terminalFont = terminalFont
        self.defaultView = defaultView
    }

    func applySettings(fontSize: Double, defaultView: String, terminalFont: String?) {
        applySettings(
            fontSize: fontSize,
            defaultView: defaultView,
            bodyFont: bodyFont,
            codeFont: codeFont,
            terminalFont: terminalFont
        )
    }

    func attach(_ context: VaultContext, state: VaultState?) async {
        if self.context?.root != context.root {
            await agentPanel.stopAndReset()
        }
        self.context = context
        openedAt = .now
        restoredViews = state?.views ?? [:]
        context.attach(self)
        agentPanel.syncProfiles(agentProfiles, apiProfiles: apiAgentProfiles, defaultProfile: agentDefaultProfile)
        await terminals.setRootAndWait(context.root)
        await ensureTerminalTools()
        // 先读取既有分栏持久化记录，并在恢复期间抑制写回，避免 openNote 循环覆盖历史多栏状态。
        let savedPanes = NotePanesStore.load(windowID: panePersistenceID, userDefaults: userDefaults)
        restoringPaneState = true
        defer { restoringPaneState = false }
        for path in state?.tabs ?? [] {
            if application?.owner(of: path, from: self) != nil {
                application?.recordDuplicate(path, window: self)
            } else { openNote(path) }
        }
        restorePaneState(from: savedPanes, fallbackSelected: state?.selected)
    }

    // MARK: 多栏水平分屏状态与持久化

    private func withPaneSync<T>(_ body: () -> T) -> T {
        let previous = syncingPaneState
        syncingPaneState = true
        defer { syncingPaneState = previous }
        return body()
    }

    private func reconcilePanesFromTabs() {
        withPaneSync {
            let validPaths = Set(tabs.map(\.path))
            if validPaths.isEmpty {
                let id = panes.first?.id ?? UUID()
                panes = [NotePane(id: id, tabPaths: [], selected: nil, ratio: 1)]
                focusedPaneID = id
                return
            }
            var seen = Set<String>()
            var next: [NotePane] = []
            for var pane in panes {
                pane.tabPaths = pane.tabPaths.filter { validPaths.contains($0) && seen.insert($0).inserted }
                guard !pane.tabPaths.isEmpty else { continue }
                if let sel = pane.selected, !pane.tabPaths.contains(sel) {
                    pane.selected = pane.tabPaths.first
                } else if pane.selected == nil {
                    pane.selected = pane.tabPaths.first
                }
                next.append(pane)
            }
            let unassigned = tabs.map(\.path).filter { !seen.contains($0) }
            if !unassigned.isEmpty {
                if next.isEmpty {
                    let id = panes.first?.id ?? UUID()
                    next = [NotePane(id: id, tabPaths: unassigned, selected: unassigned.first, ratio: 1)]
                } else {
                    let targetIndex = next.firstIndex(where: { $0.id == focusedPaneID }) ?? 0
                    next[targetIndex].tabPaths.append(contentsOf: unassigned)
                    if next[targetIndex].selected == nil {
                        next[targetIndex].selected = next[targetIndex].tabPaths.first
                    }
                }
            }
            if next.count == 1 { next[0].ratio = 1 }
            var nextFocus = next.contains(where: { $0.id == focusedPaneID }) ? focusedPaneID : next[0].id
            if let sel = selected, let idx = next.firstIndex(where: { $0.tabPaths.contains(sel) }) {
                next[idx].selected = sel
                nextFocus = next[idx].id
            }
            panes = next
            focusedPaneID = nextFocus
        }
    }

    private func reconcilePanesFromSelected() {
        withPaneSync {
            guard let sel = selected else {
                if tabs.isEmpty, !panes.isEmpty {
                    panes[0].selected = nil
                }
                return
            }
            if let idx = panes.firstIndex(where: { $0.tabPaths.contains(sel) }) {
                panes[idx].selected = sel
                focusedPaneID = panes[idx].id
            }
        }
    }

    private func normalizePanes(preferredFocusIndex: Int? = nil) {
        withPaneSync {
            let validPaths = Set(tabs.map(\.path))
            if validPaths.isEmpty {
                let id = panes.first?.id ?? UUID()
                let empty = NotePane(id: id, tabPaths: [], selected: nil, ratio: 1)
                if panes != [empty] { panes = [empty] }
                if focusedPaneID != id { focusedPaneID = id }
                if selected != nil { selected = nil }
                return
            }
            let fallbackFocusIdx = preferredFocusIndex ?? panes.firstIndex(where: { $0.id == focusedPaneID }) ?? 0
            var seen = Set<String>()
            var cleaned: [NotePane] = []
            for var pane in panes {
                pane.tabPaths = pane.tabPaths.filter { validPaths.contains($0) && seen.insert($0).inserted }
                guard !pane.tabPaths.isEmpty else { continue }
                if let sel = pane.selected, pane.tabPaths.contains(sel) {
                    // keep
                } else {
                    pane.selected = pane.tabPaths.first
                }
                if !pane.ratio.isFinite || pane.ratio <= 0 { pane.ratio = 1 }
                cleaned.append(pane)
            }
            let unassigned = tabs.map(\.path).filter { !seen.contains($0) }
            if !unassigned.isEmpty {
                if cleaned.isEmpty {
                    let id = panes.first?.id ?? UUID()
                    cleaned = [NotePane(id: id, tabPaths: unassigned, selected: unassigned.first, ratio: 1)]
                } else {
                    let targetIndex = cleaned.firstIndex(where: { $0.id == focusedPaneID })
                        ?? min(max(0, fallbackFocusIdx), cleaned.count - 1)
                    cleaned[targetIndex].tabPaths.append(contentsOf: unassigned)
                    if cleaned[targetIndex].selected == nil {
                        cleaned[targetIndex].selected = cleaned[targetIndex].tabPaths.first
                    }
                }
            }
            if cleaned.count == 1 { cleaned[0].ratio = 1 }
            let nextFocusID: UUID
            if cleaned.contains(where: { $0.id == focusedPaneID }) {
                nextFocusID = focusedPaneID
            } else {
                let adjacent = min(max(0, fallbackFocusIdx), cleaned.count - 1)
                nextFocusID = cleaned[adjacent].id
            }
            if panes != cleaned { panes = cleaned }
            if focusedPaneID != nextFocusID { focusedPaneID = nextFocusID }
            let nextSelected = cleaned.first(where: { $0.id == nextFocusID })?.selected
            if selected != nextSelected { selected = nextSelected }
            let orderedPaths = cleaned.flatMap(\.tabPaths)
            if tabs.map(\.path) != orderedPaths {
                let byPath = Dictionary(uniqueKeysWithValues: tabs.map { ($0.path, $0) })
                tabs = orderedPaths.compactMap { byPath[$0] }
            }
        }
    }

    func savePaneState() {
        guard !restoringPaneState, !releasing, application?.persistsSession != false else { return }
        if tabs.isEmpty || panes.count <= 1 {
            NotePanesStore.save(nil, windowID: panePersistenceID, userDefaults: userDefaults)
            return
        }
        let persisted = PersistedNotePanesState(
            panes: panes.compactMap { pane in
                guard !pane.tabPaths.isEmpty else { return nil }
                return PersistedNotePanesState.Pane(
                    id: pane.id,
                    tabs: pane.tabPaths,
                    selected: pane.selected ?? pane.tabPaths.first,
                    ratio: Double(pane.ratio.isFinite && pane.ratio > 0 ? pane.ratio : 1)
                )
            },
            focusedPaneID: focusedPaneID
        )
        NotePanesStore.save(persisted, windowID: panePersistenceID, userDefaults: userDefaults)
    }

    func restorePaneState(from persisted: PersistedNotePanesState?, fallbackSelected: String?) {
        withPaneSync {
            let validPaths = Set(tabs.map(\.path))
            if validPaths.isEmpty {
                let id = panes.first?.id ?? UUID()
                panes = [NotePane(id: id, tabPaths: [], selected: nil, ratio: 1)]
                focusedPaneID = id
                selected = nil
                return
            }
            guard let persisted, !persisted.panes.isEmpty else {
                let id = panes.first?.id ?? UUID()
                let ordered = tabs.map(\.path)
                let chosen = fallbackSelected.flatMap { validPaths.contains($0) ? $0 : nil } ?? ordered.first
                panes = [NotePane(id: id, tabPaths: ordered, selected: chosen, ratio: 1)]
                focusedPaneID = id
                selected = chosen
                return
            }
            var seen = Set<String>()
            var restored: [NotePane] = []
            for savedPane in persisted.panes {
                let filtered = savedPane.tabs.filter { validPaths.contains($0) && seen.insert($0).inserted }
                guard !filtered.isEmpty else { continue }
                let chosen = savedPane.selected.flatMap { filtered.contains($0) ? $0 : nil } ?? filtered.first
                let ratio = (savedPane.ratio.isFinite && savedPane.ratio > 0) ? CGFloat(savedPane.ratio) : 1
                restored.append(NotePane(id: savedPane.id, tabPaths: filtered, selected: chosen, ratio: ratio))
            }
            let remaining = tabs.map(\.path).filter { !seen.contains($0) }
            if restored.isEmpty {
                let id = panes.first?.id ?? UUID()
                let chosen = fallbackSelected.flatMap { validPaths.contains($0) ? $0 : nil } ?? remaining.first
                restored = [NotePane(id: id, tabPaths: remaining, selected: chosen, ratio: 1)]
            } else if !remaining.isEmpty {
                let focusIdx = persisted.focusedPaneID.flatMap { id in restored.firstIndex(where: { $0.id == id }) } ?? 0
                restored[focusIdx].tabPaths.append(contentsOf: remaining)
                if restored[focusIdx].selected == nil {
                    restored[focusIdx].selected = restored[focusIdx].tabPaths.first
                }
            }
            if restored.count == 1 { restored[0].ratio = 1 }
            var targetFocusID = persisted.focusedPaneID.flatMap { id in
                restored.contains(where: { $0.id == id }) ? id : nil
            }
            if targetFocusID == nil, let fallbackSelected,
               let idx = restored.firstIndex(where: { $0.tabPaths.contains(fallbackSelected) }) {
                restored[idx].selected = fallbackSelected
                targetFocusID = restored[idx].id
            }
            let finalFocusID = targetFocusID ?? restored[0].id
            if let fallbackSelected,
               let idx = restored.firstIndex(where: { $0.id == finalFocusID }),
               restored[idx].tabPaths.contains(fallbackSelected) {
                restored[idx].selected = fallbackSelected
            }
            panes = restored
            focusedPaneID = finalFocusID
            selected = restored.first(where: { $0.id == finalFocusID })?.selected
            let orderedPaths = restored.flatMap(\.tabPaths)
            let byPath = Dictionary(uniqueKeysWithValues: tabs.map { ($0.path, $0) })
            tabs = orderedPaths.compactMap { byPath[$0] }
        }
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
    }

    private func syncTerminalMenuStateIfActive() {
        if let application, application.active?.workspace !== self { return }
        SendToTerminalMenuState.sync(workspace: self)
    }

    private func syncWindowResponderAfterFocusChange(previousDocument: NoteDocument?, nextDocument: NoteDocument?) {
        guard previousDocument !== nextDocument,
              let window = application?.records.first(where: { $0.workspace === self })?.window else { return }
        guard let responder = window.firstResponder else { return }
        let belongsToOtherNote: Bool
        if let textView = responder as? DiagramTextView {
            let nextID = nextDocument.map(ObjectIdentifier.init)
            if textView.isEmbedded {
                belongsToOtherNote = nextDocument?.mountedTextView.map { !textView.isDescendant(of: $0) } ?? true
            } else {
                belongsToOtherNote = textView.representedDocument != nextID
            }
        } else if let cell = responder as? TableCellEditorTextView {
            belongsToOtherNote = cell.hostTextView !== nextDocument?.mountedTextView
        } else {
            belongsToOtherNote = false
        }
        guard belongsToOtherNote else { return }
        if let nextView = nextDocument?.mountedTextView, nextView.window === window {
            _ = window.makeFirstResponder(nextView)
        } else {
            _ = window.makeFirstResponder(nil)
        }
    }

    /// 切换焦点分栏（可选同时切换该栏活跃标签），保持保存旧文档、大纲/反链/查找/菜单与会话同步。
    func focusPane(_ paneID: UUID, selecting path: String? = nil, savePrevious: Bool = true) {
        guard let idx = panes.firstIndex(where: { $0.id == paneID }) else { return }
        let nextSelected: String?
        if let path, panes[idx].tabPaths.contains(path) {
            nextSelected = path
        } else {
            nextSelected = panes[idx].selected ?? panes[idx].tabPaths.first
        }
        let previousSelected = selected
        let previousDocument = current?.document
        let changedFocus = focusedPaneID != paneID
        let changedSelection = previousSelected != nextSelected || panes[idx].selected != nextSelected
        guard changedFocus || changedSelection || folderSelection != nil else { return }
        folderSelection = nil
        if previousSelected != nextSelected, focusSession != nil {
            exitFocus(restore: false)
        }
        if previousSelected != nextSelected, savePrevious, let previousDocument {
            Task { await previousDocument.saveNow() }
        }
        if let pendingLinkHeading, pendingLinkHeading.path != nextSelected {
            self.pendingLinkHeading = nil
        }
        withPaneSync {
            panes[idx].selected = nextSelected
            focusedPaneID = paneID
            selected = nextSelected
        }
        syncWindowResponderAfterFocusChange(previousDocument: previousDocument, nextDocument: current?.document)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
    }

    /// 迁移同窗内活跃文档的原生编辑表面（保留未保存文本与撤销栈）。
    private func prepareDocumentForPaneTransfer(_ path: String) {
        guard let tab = tabs.first(where: { $0.path == path }), let document = tab.document else { return }
        if let coordinator = document.viewOwner as? NoteText.EditorCoordinator {
            if document.transferredEditor == nil {
                document.transferredEditor = coordinator.host?.take()
            }
        } else if let coordinator = document.viewOwner as? ReadingText.Coordinator {
            coordinator.detach()
        }
    }

    func canSplitTabRight(_ path: String? = nil, availableWidth: CGFloat? = nil) -> Bool {
        guard !preparingClose, !releasing else { return false }
        guard let target = path ?? selected,
              !closingTabs.contains(target),
              let tab = tabs.first(where: { $0.path == target }),
              tab.document?.marked != true,
              let source = pane(containing: target),
              source.tabPaths.count > 1 else { return false }
        let width = availableWidth ?? currentSplitAvailableWidth
        return NoteSplitPolicy.canAddSplit(currentPaneCount: panes.count, availableWidth: width)
    }

    /// 将标签向右拆出独立分栏（源栏保留其他标签与既有选中项，不重新加载文档且保留撤销栈）。
    @discardableResult
    func splitTabRight(
        _ path: String? = nil,
        after targetPaneID: UUID? = nil,
        availableWidth: CGFloat? = nil
    ) -> Bool {
        guard let target = path ?? selected,
              canSplitTabRight(target, availableWidth: availableWidth),
              let sourceIndex = panes.firstIndex(where: { $0.tabPaths.contains(target) }),
              let removedIndex = panes[sourceIndex].tabPaths.firstIndex(of: target) else { return false }
        let previousDocument = current?.document
        if focusSession != nil { exitFocus(restore: false) }
        prepareDocumentForPaneTransfer(target)
        let anchorIndex = targetPaneID.flatMap { id in panes.firstIndex(where: { $0.id == id }) } ?? sourceIndex
        let splitRatio = max(0.1, panes[anchorIndex].ratio / 2)
        let newPane = NotePane(tabPaths: [target], selected: target, ratio: splitRatio)
        withPaneSync {
            panes[sourceIndex].tabPaths.remove(at: removedIndex)
            if panes[sourceIndex].selected == target {
                let remaining = panes[sourceIndex].tabPaths
                panes[sourceIndex].selected = remaining.isEmpty
                    ? nil
                    : remaining[min(removedIndex, remaining.count - 1)]
            }
            panes[anchorIndex].ratio = splitRatio
            panes.insert(newPane, at: anchorIndex + 1)
            focusedPaneID = newPane.id
            selected = target
        }
        normalizePanes()
        syncWindowResponderAfterFocusChange(previousDocument: previousDocument, nextDocument: current?.document)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
        return true
    }

    /// 将标签移入同窗另一分栏并聚焦；若源分栏因此变空则自动折叠。
    @discardableResult
    func moveTab(_ path: String, toPane targetPaneID: UUID) -> Bool {
        guard !preparingClose, !releasing, !closingTabs.contains(path),
              let tab = tabs.first(where: { $0.path == path }),
              tab.document?.marked != true,
              let sourceIndex = panes.firstIndex(where: { $0.tabPaths.contains(path) }),
              let targetIndex = panes.firstIndex(where: { $0.id == targetPaneID }) else { return false }
        if sourceIndex == targetIndex {
            focusPane(targetPaneID, selecting: path)
            return true
        }
        let previousDocument = current?.document
        if focusSession != nil { exitFocus(restore: false) }
        prepareDocumentForPaneTransfer(path)
        withPaneSync {
            if let removedIndex = panes[sourceIndex].tabPaths.firstIndex(of: path) {
                panes[sourceIndex].tabPaths.remove(at: removedIndex)
                if panes[sourceIndex].selected == path {
                    let remaining = panes[sourceIndex].tabPaths
                    panes[sourceIndex].selected = remaining.isEmpty
                        ? nil
                        : remaining[min(removedIndex, remaining.count - 1)]
                }
            }
            if !panes[targetIndex].tabPaths.contains(path) {
                panes[targetIndex].tabPaths.append(path)
            }
            panes[targetIndex].selected = path
            focusedPaneID = targetPaneID
            selected = path
        }
        normalizePanes()
        syncWindowResponderAfterFocusChange(previousDocument: previousDocument, nextDocument: current?.document)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
        return true
    }

    func canOpenNoteInNewSplit(_ path: String, availableWidth: CGFloat? = nil) -> Bool {
        guard !releasing, !preparingClose else { return false }
        if let owner = application?.owner(of: path, from: self), owner.workspace !== self {
            return true
        }
        if pane(containing: path) != nil {
            return true
        }
        if tabs.isEmpty {
            return true
        }
        let width = availableWidth ?? currentSplitAvailableWidth
        return NoteSplitPolicy.canAddSplit(currentPaneCount: panes.count, availableWidth: width)
    }

    /// 文件树「在新分栏打开」：
    /// - 已在他窗打开：激活该窗并定位；
    /// - 已在本窗打开：若所在分栏 > 1 标签且宽够则拆入新栏，否则直接聚焦并激活该标签；
    /// - 未打开且空工作区：直接打开至单一分栏（不产生非法空首栏）；
    /// - 未打开且已有标签：宽够时向右新建分栏并聚焦，宽不足时提示且不暴露 px/pt。
    @discardableResult
    func openNoteInNewSplit(_ path: String, availableWidth: CGFloat? = nil) -> Bool {
        folderSelection = nil
        guard vault != nil, !releasing, !preparingClose else { return false }
        if let owner = application?.owner(of: path, from: self), owner.workspace !== self {
            owner.workspace.openNote(path)
            application?.activate(owner)
            return true
        }
        let width = availableWidth ?? currentSplitAvailableWidth
        if let existing = pane(containing: path) {
            if existing.tabPaths.count > 1 && canSplitTabRight(path, availableWidth: width) {
                return splitTabRight(path, availableWidth: width)
            }
            focusPane(existing.id, selecting: path)
            return true
        }
        if tabs.isEmpty {
            openNote(path)
            return true
        }
        guard NoteSplitPolicy.canAddSplit(currentPaneCount: panes.count, availableWidth: width) else {
            showKnowledgeMessage(L10n.string("Not enough width to split"))
            return false
        }
        let previousDocument = current?.document
        if focusSession != nil { exitFocus(restore: false) }
        if let previousDocument { Task { await previousDocument.saveNow() } }
        if let pendingLinkHeading, pendingLinkHeading.path != path { self.pendingLinkHeading = nil }
        noteOpenStartedAt = ProcessInfo.processInfo.systemUptime
        noteOpenPhases = [:]
        let focusIndex = panes.firstIndex(where: { $0.id == focusedPaneID }) ?? max(0, panes.count - 1)
        let splitRatio = max(0.1, panes[focusIndex].ratio / 2)
        let newPane = NotePane(tabPaths: [path], selected: path, ratio: splitRatio)
        withPaneSync {
            panes[focusIndex].ratio = splitRatio
            panes.insert(newPane, at: focusIndex + 1)
            tabs.append(NoteTab(path: path))
            focusedPaneID = newPane.id
            selected = path
        }
        normalizePanes()
        load(path)
        syncWindowResponderAfterFocusChange(previousDocument: previousDocument, nextDocument: current?.document)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
        return true
    }

    func updatePaneRatios(_ ratios: [CGFloat]) {
        guard ratios.count == panes.count, panes.count > 1 else { return }
        let sanitized = ratios.map { ($0.isFinite && $0 > 0) ? $0 : 1 }
        var changed = false
        for idx in panes.indices {
            if abs(panes[idx].ratio - sanitized[idx]) > 0.001 {
                changed = true
                break
            }
        }
        guard changed else { return }
        withPaneSync {
            for idx in panes.indices {
                panes[idx].ratio = sanitized[idx]
            }
        }
        savePaneState()
    }

    /// M21 跨窗拆出新建同库窗时原子同步 `tabs`、`panes`、`focusedPaneID` 与 `selected`。
    func adoptTransferredTab(_ tab: NoteTab) {
        let pane = NotePane(tabPaths: [tab.path], selected: tab.path, ratio: 1)
        withPaneSync {
            tabs = [tab]
            panes = [pane]
            focusedPaneID = pane.id
            selected = tab.path
        }
        if let document = tab.document { bind(document) }
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
    }

    // MARK: 统一工具标签

    /// 按需建立或接管布局中的终端工具：默认布局不含终端，不提前拉起进程；
    /// 若从已保存布局或旧盘迁移中恢复出终端占位，则按其 UUID 接管单个 Shell 会话。
    func ensureTerminalTools() async {
        guard let layout else { return }
        guard let root else {
            layout.removeAllTerminalTools()
            await terminals.trim(to: [])
            return
        }
        if let first = layout.terminalIDs.first {
            layout.keepOnlyTerminal(first)
            terminals.adopt(id: first, root: root)
            await terminals.trim(to: [first])
        } else {
            await terminals.trim(to: [])
        }
    }

    /// 工具标签的新增与关闭只改布局；Layout.onChange → ApplicationWorkspace.layoutChanged
    /// 已经统一持久化布局与会话，这里不再重复调度。
    @discardableResult
    func addShell(to groupID: UUID? = nil) -> TerminalTab? {
        guard root != nil, let layout, let tab = terminals.createShell() else { return nil }
        layout.add(.terminal(tab.id), to: groupID ?? layout.defaultTerminalGroupID)
        layout.reveal(.terminal(tab.id))
        terminals.focusSoon()
        return tab
    }

    /// 在指定区域新建终端。区域按钮的补位不能经过默认终端组，
    /// 因为默认组可能已经被用户拖到另一侧栏。
    @discardableResult
    func addShell(in region: Region) -> TerminalTab? {
        guard root != nil, let layout, let tab = terminals.createShell() else { return nil }
        layout.add(.terminal(tab.id), in: region)
        layout.reveal(.terminal(tab.id))
        terminals.focusSoon()
        return tab
    }

    func showAgentPanel(selectingProfileID profileID: String? = nil) {
        showStaticTool(.agent, in: .right)
        if let profileID {
            agentPanel.selectProfile(profileID)
        }
        agentPanel.requestInputFocus()
    }

    func newAgentSessionFromMenu() {
        guard root != nil else { return }
        showAgentPanel()
        agentPanel.newSession()
    }

    func attachCurrentNoteToAgentFromMenu() {
        if agentPanel.attachCurrentNote() { showAgentPanel() }
    }

    func attachSelectionToAgentFromMenu(window: NSWindow?) {
        if agentPanel.attachCurrentSelection(window: window) { showAgentPanel() }
    }

    /// 刷新已打开且未修改的文档标签，及时同步 Agent 对磁盘的外部改动。
    func refreshCleanOpenDocuments() {
        for tab in tabs {
            guard let document = tab.document else { continue }
            guard !document.dirty, !document.marked, document.issue != .conflict else { continue }
            document.refresh()
        }
    }

    func installCLISymlinkFromMenu() {
        do {
            let destination = try CLIHelper.installSymlink()
            let alert = NSAlert()
            alert.alertStyle = .informational
            alert.messageText = L10n.string("Command Line Tool Linked")
            alert.informativeText = destination.path
            alert.addButton(withTitle: L10n.string("OK"))
            alert.runModal()
        } catch {
            let alert = NSAlert()
            alert.alertStyle = .warning
            alert.messageText = L10n.string("Unable to Link Command Line Tool")
            alert.informativeText = error.localizedDescription
            alert.addButton(withTitle: L10n.string("OK"))
            alert.runModal()
        }
    }

    func copyMCPConfigurationFromMenu() {
        _ = CLIHelper.copyMCPConfiguration(vaultPath: root)
    }

    static let menuPanels: [StaticTool] = [.files, .search, .tags, .outline, .backlinks, .changes]

    func showMenuPanel(_ panel: StaticTool) {
        let region: Region = switch panel {
        case .files, .search, .tags: .left
        case .outline, .backlinks, .changes, .agent: .right
        }
        showStaticTool(panel, in: region)
    }

    func showStaticTool(_ tool: StaticTool, in region: Region = .left) {
        guard let layout else { return }
        if layout.reveal(.tool(tool)) { return }
        if let group = layout.availableGroups(in: region).first {
            layout.add(.tool(tool), to: group.id)
        } else {
            layout.add(.tool(tool), in: region)
        }
    }

    /// 关闭工具标签。终端只终止自己的进程组，其它工具与会话不变。
    func closeTool(_ tool: ToolID) {
        if let id = tool.terminalID {
            Task { await closeTerminal(id) }
        } else {
            layout?.remove(tool)
        }
    }

    func closeTerminal(_ id: UUID) async {
        guard closingTerminals.insert(id).inserted else { return }
        defer { closingTerminals.remove(id) }
        if terminals.hasForegroundTask(for: id),
           !confirmActiveTasks(ActiveTasksSummary(activeTerminals: 1), action: .terminalTab) { return }
        await terminals.stopAndRemove(id)
        layout?.remove(.terminal(id))
    }

    /// ⌃`：显示并聚焦最近使用的终端；没有终端时创建一个默认 Shell。
    func showTerminal(focus: Bool = true) {
        guard let layout else { return }
        if let id = layout.currentTerminalID ?? layout.terminalIDs.first {
            if terminals.tab(id) == nil, let root { terminals.adopt(id: id, root: root) }
            layout.reveal(.terminal(id))
        } else {
            _ = addShell(to: nil)
        }
        if focus { terminals.focusSoon() }
    }

    func clearTerminal() { terminals.clearScreen() }

    /// 工具栏显示区域；空区域补一个默认工具，+ 始终可达。
    func toggleRegion(_ region: Region) {
        guard let layout else { return }
        if layout.isShown(region) {
            layout.visible[region] = false
            return
        }
        if layout.availableGroups(in: region).isEmpty {
            if let added = layout.ensureGroup(in: region), let id = added.terminalID, let root {
                terminals.adopt(id: id, root: root)
            }
        }
        layout.visible[region] = true
    }

    func resetLayout() {
        guard let layout else { return }
        layout.reset()
        Task { await ensureTerminalTools() }
    }

    func chooseFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = L10n.string("Open folder")
        panel.begin { [weak self] response in
            guard response == .OK, let path = panel.url?.path else { return }
            Task { await self?.openFolder(path) }
        }
    }

    func openFolder(_ path: String) async { await application?.openFolder(path, source: self) }

    func closeFolder() async {
        guard !closingFolder else { return }
        closingFolder = true
        defer { closingFolder = false }
        guard confirmActiveTasks(activeTasks, action: .close) else { return }
        guard await prepareDocumentsForClose() == .ready else { return }
        await application?.detach(self)
    }

    /// 非最后窗口关闭时先持久化，再释放本窗口文档和 PTY。
    func releaseDocuments() async {
        releasing = true
        defer { releasing = false }
        focusSession = nil
        syncFocusDiagramMenu()
        application?.cancelTabDrags(in: self)
        // 加载占位在打开完成前保留；库关闭与再次打开也不能重叠创建会话。
        for task in loadTasks.values { await task.value }
        epoch = UUID()
        for tab in tabs { tab.document?.stopForShutdown() }
        await terminals.setRootAndWait(nil)
        await agentPanel.stopAndReset()
        changes.reset()
        quickOpenTask?.cancel(); searchTask?.cancel(); searchCancellation?.cancel()
        knowledgeNavigation?.cancel(); knowledgeMessageTask?.cancel()
        knowledgeMessage = nil; selectedTag = nil; tagFilter = ""; pendingLinkHeading = nil
        context?.detach(self)
        context = nil
        withPaneSync {
            tabs = []
            selected = nil
            let empty = NotePane()
            panes = [empty]
            focusedPaneID = empty.id
        }
        activeTabDropTarget = nil
        loads = [:]
        closingTabs = []; pendingSearchReveals = [:]; restoredViews = [:]
        quickOpenVisible = false; quickOpenResults = []; searchResults = []; searchLoading = false
    }

    func applyVaultEvents(_ batches: [TreeBatch]) {
        var refresh = Set<String>()
        for batch in batches {
            for path in batch.removed where tabs.contains(where: { $0.path == path }) { refresh.insert(path) }
            for item in batch.upserted where tabs.contains(where: { $0.path == item.path }) { refresh.insert(item.path) }
            if let issue = batch.errors.first { error = L10n.errorKey(issue) }
        }
        for path in refresh {
            if let document = tabs.first(where: { $0.path == path })?.document { document.refresh() }
            else { load(path) }
        }
        // 外部向库中新增图片等附件时，刷新已开笔记及嵌入卡片里的缺失图片占位符并清理失败缓存。
        let hasMissingMedia = tabs.contains { tab in
            tab.document?.mountedTextView?.mediaViews.contains(where: { $0.hasMissingImageMedia }) == true
        }
        if hasMissingMedia {
            Task { @MainActor [weak self] in
                await LocalImageCache.shared.invalidateFailed()
                await EmbedRenderer.shared.invalidateFailedMedia()
                guard let self else { return }
                for tab in self.tabs {
                    guard let view = tab.document?.mountedTextView,
                          view.mediaViews.contains(where: { $0.hasMissingImageMedia }) else { continue }
                    for media in view.mediaViews {
                        media.reloadEmbeddedMediaIfNeeded()
                    }
                    if view.isReading { view.readingCoordinator?.refresh(force: true) }
                    else { view.editingCoordinator?.schedule(force: true) }
                }
            }
        }
    }

    /// 回滚后只刷新受影响的干净标签；脏编辑、组合输入和活动冲突由面板预先阻止。
    func refreshAfterRollback(_ paths: Set<String>) {
        guard !paths.isEmpty else { return }
        for path in paths {
            guard let document = tabs.first(where: { $0.path == path })?.document else { continue }
            guard !document.dirty, !document.marked, document.issue != .conflict else { continue }
            document.refresh()
        }
    }

    /// 未保存输入、组合输入或活动冲突的标签不允许被回滚静默覆盖。
    func hasUnsavedEdits(in paths: Set<String>) -> Bool {
        tabs.contains { tab in
            guard paths.contains(tab.path), let document = tab.document else { return false }
            return document.dirty || document.marked || document.issue == .conflict
        }
    }

    /// 后台线程更新完搜索内容后回到主线程：记录索引就绪，刷新正在显示的搜索结果
    func searchIndexUpdated(changed: Bool, scanFinished: Bool) {
        guard changed || scanFinished, !scanning else { return }
        if quickOpenVisible, !quickOpenMarked { updateQuickOpen(query: quickOpenQuery, marked: false) }
        if !searchMarked, !searchQuery.isEmpty { updateSearch(query: searchQuery, marked: false) }
    }

    func openNote(_ path: String, in paneID: UUID? = nil, savePrevious: Bool = true) {
        folderSelection = nil
        guard vault != nil, !releasing, !preparingClose else { return }
        if let owner = application?.owner(of: path, from: self), owner.workspace !== self {
            owner.workspace.openNote(path, savePrevious: savePrevious)
            application?.activate(owner)
            return
        }
        if let existing = pane(containing: path) {
            focusPane(existing.id, selecting: path, savePrevious: savePrevious)
            return
        }
        if selected != path || current?.document == nil {
            noteOpenStartedAt = ProcessInfo.processInfo.systemUptime
            noteOpenPhases = [:]
        }
        let previousDocument = current?.document
        if selected != path, focusSession != nil { exitFocus(restore: false) }
        if selected != path, savePrevious, let previousDocument { Task { await previousDocument.saveNow() } }
        if let pendingLinkHeading, pendingLinkHeading.path != path { self.pendingLinkHeading = nil }
        let targetIndex = paneID.flatMap { id in panes.firstIndex(where: { $0.id == id }) }
            ?? panes.firstIndex(where: { $0.id == focusedPaneID })
            ?? 0
        withPaneSync {
            if panes.isEmpty {
                let fresh = NotePane(tabPaths: [path], selected: path, ratio: 1)
                panes = [fresh]
                focusedPaneID = fresh.id
            } else {
                panes[targetIndex].tabPaths.append(path)
                panes[targetIndex].selected = path
                focusedPaneID = panes[targetIndex].id
            }
            if !tabs.contains(where: { $0.path == path }) {
                tabs.append(NoteTab(path: path))
            }
            selected = path
        }
        normalizePanes()
        load(path)
        syncWindowResponderAfterFocusChange(previousDocument: previousDocument, nextDocument: current?.document)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
    }

    func presentQuickOpen() {
        guard vault != nil else { return }
        quickOpenVisible = true
        quickOpenQuery = ""
        quickOpenSelection = 0
        updateQuickOpen(query: "", marked: false)
    }

    func dismissQuickOpen() {
        quickOpenVisible = false
        quickOpenTask?.cancel()
    }

    func moveQuickOpenSelection(_ delta: Int) {
        guard !quickOpenResults.isEmpty else { return }
        quickOpenSelection = (quickOpenSelection + delta + quickOpenResults.count) % quickOpenResults.count
    }

    func activateQuickOpenSelection() {
        guard quickOpenResults.indices.contains(quickOpenSelection) else { return }
        let path = quickOpenResults[quickOpenSelection].path
        dismissQuickOpen()
        openNote(path)
    }

    func updateQuickOpen(query: String, marked: Bool) {
        quickOpenQuery = query
        quickOpenMarked = marked
        quickOpenTask?.cancel()
        guard !marked, let handle = vault else { return }
        quickOpenTask = Task { [weak self] in
            let results = await Task.detached {
                handle.quickOpen(query: query, limit: 50)
            }.value
            guard let self, !Task.isCancelled, self.quickOpenVisible else { return }
            self.quickOpenResults = results
            self.quickOpenSelection = min(self.quickOpenSelection, max(0, results.count - 1))
        }
    }

    func showSearchPanel() {
        guard root != nil else { return }
        showStaticTool(.search, in: .left)
        searchFocusRequest += 1
        searchTask?.cancel()
        searchCancellation?.cancel()
        searchQuery = ""
        searchResults = []
        searchLoading = false
        searchMarked = false
    }

    func updateSearch(query: String, marked: Bool) {
        searchQuery = query
        searchMarked = marked
        searchTask?.cancel()
        searchCancellation?.cancel()
        guard !marked, let handle = vault else {
            searchLoading = false
            return
        }
        guard !query.isEmpty else {
            searchResults = []
            searchLoading = false
            return
        }
        let cancellation = SearchCancellation()
        searchCancellation = cancellation
        searchLoading = true
        searchTask = Task { [weak self] in
            let results = await Task.detached {
                handle.search(query: query, maxMatchesPerNote: 5, cancellation: cancellation)
            }.value
            guard let self, !Task.isCancelled, self.searchQuery == query else { return }
            self.searchResults = results
            self.searchLoading = false
        }
    }

    func waitForSearchTasks() async {
        await quickOpenTask?.value
        await searchTask?.value
    }

    func openSearchResult(path: String, start: Int, length: Int, savePrevious: Bool = true) {
        if let owner = application?.owner(of: path, from: self), owner.workspace !== self {
            owner.workspace.openSearchResult(path: path, start: start, length: length, savePrevious: savePrevious)
            application?.activate(owner)
            return
        }
        // 同篇搜索结果与反链也必须在正文层可见，专注覆盖层不能吞掉这次定位。
        if focusSession != nil { exitFocus(restore: false) }
        pendingSearchReveals[path] = (start, length)
        if selected == path, let document = current?.document {
            revealSearch(document: document, start: start, length: length)
        } else {
            if let existing = tabs.first(where: { $0.path == path })?.document {
                existing.sourceAnchor = start
                existing.sourceSelectionLength = length
                existing.sourceAnchorViewportOffset = nil
            }
            openNote(path, savePrevious: savePrevious)
            if let document = tabs.first(where: { $0.path == path })?.document {
                let expectedEpoch = epoch
                let expectedContext = context
                Task { @MainActor [weak self, weak document] in
                    await Task.yield()
                    guard let self, let document,
                          self.epoch == expectedEpoch,
                          self.context === expectedContext,
                          self.selected == path,
                          self.current?.document === document else { return }
                    self.revealSearch(document: document, start: start, length: length)
                }
            }
        }
    }

    func showTag(_ tag: String) {
        knowledgeMessage = nil
        selectedTag = tag
        tagFilter = ""
        showStaticTool(.tags)
    }

    func openBacklink(_ entry: BacklinkInfo) {
        let path = entry.source
        let owner = application?.owner(of: path, from: self)?.workspace ?? self
        guard let document = owner.tabs.first(where: { $0.path == path })?.document,
              document.dirty else {
            openSearchResult(path: path, start: Int(entry.startUtf16),
                             length: Int(entry.lengthUtf16), savePrevious: false)
            return
        }
        // 索引偏移来自保存时的快照；脏文档必须按实时正文重新定位，避免跳到旧位置。
        let handle = context?.handle
        let target = entry.target, heading = entry.heading, alias = entry.alias
        let embed = entry.embed, inDiagram = entry.inDiagram, line = entry.line
        let original = Int(entry.startUtf16)
        let expectedContext = context
        let expectedEpoch = epoch
        Task { @MainActor [weak self, weak document] in
            guard let self, let document,
                  self.epoch == expectedEpoch,
                  self.context === expectedContext,
                  self.context != nil else { return }
            let text = (try? await document.io.perform { try $0.snapshot().text }) ?? document.text
            guard self.epoch == expectedEpoch, self.context === expectedContext else { return }
            var start = original
            var length = Int(entry.lengthUtf16)
            if let handle {
                let markup = await Task.detached {
                    handle.knowledgeMarkup(path: path, text: text)
                }.value
                guard self.epoch == expectedEpoch, self.context === expectedContext else { return }
                let candidates = markup.links.filter {
                    $0.target == target && $0.heading == heading && $0.alias == alias
                        && $0.embed == embed && $0.inDiagram == inDiagram
                }
                let link = candidates.first(where: { Int($0.line) == Int(line) })
                    ?? candidates.min { abs(Int($0.startUtf16) - original) < abs(Int($1.startUtf16) - original) }
                if let link {
                    start = Int(link.startUtf16)
                    length = Int(link.lengthUtf16)
                } else {
                    start = Self.lineStart(line, in: text)
                    length = 0
                }
            }
            guard self.epoch == expectedEpoch, self.context === expectedContext else { return }
            self.openSearchResult(path: path, start: start, length: length, savePrevious: false)
        }
    }

    private static func lineStart(_ line: UInt64, in text: String) -> Int {
        let source = text as NSString
        guard line > 1 else { return 0 }
        var location = 0
        for _ in 1..<line {
            guard location < source.length else { return source.length }
            location = NSMaxRange(source.lineRange(for: NSRange(location: location, length: 0)))
        }
        return min(location, source.length)
    }

    func openLinkFromFocus(session: DiagramFocusSession, target: String, heading: String?) {
        exitFocus(restore: false)
        openLink(source: session.note, target: target, heading: heading)
    }

    func openLink(source: String, target: String, heading: String?) {
        guard let context else { return }
        if let application {
            knowledgeNavigation?.cancel()
            knowledgeNavigation = Task { [weak self] in
                guard let self, self.context === context else { return }
                _ = await SourceNavigator.openWikiLink(
                    sourcePath: source,
                    target: target,
                    heading: heading,
                    vaultWorkspace: self,
                    application: application
                )
            }
            return
        }
        let handle = context.handle
        knowledgeNavigation?.cancel()
        knowledgeNavigation = Task { [weak self] in
            let link = await Task.detached { handle.resolveLink(sourcePath: source, rawTarget: target) }.value
            guard !Task.isCancelled, let self, self.context === context, self.selected == source else { return }
            if let path = link.resolvedPath {
                openResolvedLink(path: path, heading: heading)
            } else if link.resolutionKind == "ambiguous" {
                showKnowledgeMessage(L10n.string("Several notes match “%@”: %@", target,
                                                 link.candidates.prefix(3).joined(separator: ", ")))
            } else if link.resolutionKind == "broken" {
                showKnowledgeMessage(L10n.string("No note found for “%@”", target))
            }
        }
    }

    func openSourceLink(source: String, rawLink: String) {
        guard let application else { return }
        let sourceFilePath: String
        if let root, !source.isEmpty {
            sourceFilePath = URL(fileURLWithPath: root).appendingPathComponent(source).path
        } else {
            sourceFilePath = root ?? ""
        }
        knowledgeNavigation?.cancel()
        knowledgeNavigation = Task { [weak self] in
            guard let self else { return }
            _ = await SourceNavigator.openSourceLink(
                rawLink: rawLink,
                sourceFilePath: sourceFilePath,
                vaultWorkspace: self,
                application: application
            )
        }
    }

    /// 打开或聚焦库内笔记并精准滚至 `reveal` 行区间与高亮闪烁（支持多栏跨栏聚焦与异步加载 `pendingLineReveal`）。
    func openNoteAtLine(path: String, reveal: SourceLineReveal, savePrevious: Bool = true) {
        if let owner = application?.owner(of: path, from: self), owner.workspace !== self {
            owner.workspace.openNoteAtLine(path: path, reveal: reveal, savePrevious: savePrevious)
            application?.activate(owner)
            return
        }
        if focusSession != nil { exitFocus(restore: false) }
        knowledgeMessage = nil
        pendingLinkHeading = nil
        pendingLineReveals[path] = reveal
        if selected == path, let document = current?.document {
            revealLine(document: document, reveal: reveal)
        } else {
            if let existing = tabs.first(where: { $0.path == path })?.document {
                existing.pendingLineReveal = reveal
            }
            openNote(path, savePrevious: savePrevious)
            if let document = tabs.first(where: { $0.path == path })?.document {
                let expectedEpoch = epoch
                let expectedContext = context
                Task { @MainActor [weak self, weak document] in
                    await Task.yield()
                    guard let self, let document,
                          self.epoch == expectedEpoch,
                          self.context === expectedContext,
                          self.selected == path,
                          self.current?.document === document else { return }
                    self.revealLine(document: document, reveal: reveal)
                }
            }
        }
    }

    private func revealLine(document: NoteDocument, reveal: SourceLineReveal) {
        if let path = tabs.first(where: { $0.document === document })?.path {
            pendingLineReveals.removeValue(forKey: path)
        }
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

    /// 已由内核解析出的路径（嵌入卡片正文里的链接）直接打开，不再按宿主笔记重新解析。
    func openResolvedLink(path: String, heading: String?) {
        guard context != nil else { return }
        knowledgeMessage = nil
        let owner = application?.owner(of: path, from: self)
        let workspace = owner?.workspace ?? self
        workspace.pendingLinkHeading = heading.map { (path, $0) }
        workspace.openNote(path, savePrevious: false)
        workspace.revealPendingLinkHeading()
        if let owner, workspace !== self { application?.activate(owner) }
    }

    private func revealPendingLinkHeading() {
        guard let request = pendingLinkHeading, selected == request.path, let document = current?.document,
              document.outlineRevision == document.revision else { return }
        pendingLinkHeading = nil
        let title = request.heading.trimmingCharacters(in: .whitespacesAndNewlines)
        if let heading = document.headings.first(where: {
            $0.title.trimmingCharacters(in: .whitespacesAndNewlines).caseInsensitiveCompare(title) == .orderedSame
        }) {
            openSearchResult(path: request.path, start: Int(heading.start), length: 0, savePrevious: false)
        } else {
            showKnowledgeMessage(L10n.string("No heading found for “%@”", title))
        }
    }

    func showKnowledgeMessage(_ message: String) {
        knowledgeMessageTask?.cancel()
        knowledgeMessage = message
        knowledgeMessageTask = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(5)) } catch { return }
            self?.knowledgeMessage = nil
        }
    }

    func revealHeading(_ heading: DocumentHeading, path: String? = nil) {
        let path = path ?? current?.path
        guard let path else { return }
        let owner = application?.owner(of: path, from: self)?.workspace ?? self
        guard let document = owner.tabs.first(where: { $0.path == path })?.document,
              document.outlineRevision == document.revision else { return }
        document.activeHeadingStart = Int(heading.start)
        openSearchResult(path: path, start: Int(heading.start), length: 0)
    }

    private func revealSearch(document: NoteDocument, start: Int, length: Int) {
        if let path = tabs.first(where: { $0.document === document })?.path {
            pendingSearchReveals.removeValue(forKey: path)
        }
        document.sourceAnchor = start
        document.sourceSelectionLength = length
        document.sourceAnchorViewportOffset = nil
        guard let view = document.mountedTextView else { return }
        if let coordinator = view.readingCoordinator {
            coordinator.reveal(source: start, length: length)
        } else {
            let location = max(0, min(start, view.sourceUTF16Length))
            view.revealCharacter(at: location)
            view.setSelectedRange(NSRange(location: location, length: min(length, view.sourceUTF16Length - location)))
        }
    }

    #if DEBUG
    /// 自检用：全文搜索词由检查脚本传入，界面代码里不写死文字
    func searchPerformanceSamples(fullTextQuery: String) async -> (quickOpen: [Double], fullText: [Double])? {
        guard vault != nil, searchIndexReadyMilliseconds != nil else { return nil }
        var quickOpen: [Double] = []
        quickOpenVisible = true
        for _ in 0..<20 {
            for query in ["n", "no", "not", "note"] {
                let start = DispatchTime.now().uptimeNanoseconds
                updateQuickOpen(query: query, marked: false)
                await quickOpenTask?.value
                quickOpen.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000)
            }
        }
        quickOpenVisible = false
        var fullText: [Double] = []
        for _ in 0..<20 {
            let start = DispatchTime.now().uptimeNanoseconds
            updateSearch(query: fullTextQuery, marked: false)
            await searchTask?.value
            fullText.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000)
        }
        return (quickOpen, fullText)
    }
    #endif

    private func load(_ path: String) {
        guard let core, let root, loads[path] == nil, !releasing else { return }
        let request = epoch
        let revision = UUID()
        let queuedAt = ProcessInfo.processInfo.systemUptime
        loads[path] = revision
        loadTasks[path] = Task { [weak self] in
            let result = await Task.detached { Result {
                let openStarted = ProcessInfo.processInfo.systemUptime
                let session = try core.openDocument(vault: root, path: path)
                let openFinished = ProcessInfo.processInfo.systemUptime
                let initial = try session.initial()
                let initialFinished = ProcessInfo.processInfo.systemUptime
                return (DocumentIO(session: session, url: URL(fileURLWithPath: root).appendingPathComponent(path)), initial,
                        openFinished - openStarted, initialFinished - openFinished, initialFinished)
            } }.value
            guard let self, self.epoch == request, self.loads[path] == revision, let index = self.tabs.firstIndex(where: { $0.path == path }) else { return }
            self.loads[path] = nil; self.loadTasks[path] = nil
            self.tabs[index].loading = false
            switch result {
            case .success(let loaded):
                let stored = restoredViews[path] ?? recent.first(where: { $0.path == root })?.views?[path] ?? defaultView
                // 新建笔记直接进入编辑视图，不读取历史视图记录。
                let reading = pendingEditingPaths.remove(path) == nil && stored != "editing"
                let document = NoteDocument(io: loaded.0, initial: loaded.1, prepareSourceStyles: !reading)
                if let lineReveal = pendingLineReveals.removeValue(forKey: path) {
                    let computed = SourceLineUtilities.utf16Range(for: lineReveal, in: document.text)
                    #if DEBUG
                    document.lastRevealedLineRange = computed.clampedStartLine...computed.clampedEndLine
                    #endif
                    document.sourceAnchor = computed.range.location
                    document.sourceSelectionLength = 0
                    document.sourceAnchorViewportOffset = nil
                    document.pendingLineReveal = lineReveal
                } else if let reveal = pendingSearchReveals.removeValue(forKey: path) {
                    document.sourceAnchor = reveal.start
                    document.sourceSelectionLength = reveal.length
                    document.sourceAnchorViewportOffset = nil
                }
                document.reading = reading
                self.bind(document)
                self.tabs[index].document = document; self.tabs[index].error = nil
                self.revealPendingLinkHeading()
                self.scheduleSessionSave()
                self.noteOpenPhases = ["load_task_wait_ms": max(0, loaded.4 - queuedAt - loaded.2 - loaded.3) * 1000,
                                       "open_document_ms": loaded.2 * 1000,
                                       "initial_snapshot_ms": loaded.3 * 1000,
                                       "main_actor_handoff_ms": max(0, ProcessInfo.processInfo.systemUptime - loaded.4) * 1000]
            case .failure(let error): self.tabs[index].error = L10n.macError(error)
            }
            if self.closingTabs.contains(path) {
                if let document = self.tabs.first(where: { $0.path == path })?.document {
                    self.closeTabWhenPersisted(path, document, epoch: request)
                } else { self.removeTab(path) }
            }
        }
    }

    func closeTab(_ path: String? = nil) {
        guard !preparingClose else { return }
        guard let target = path ?? selected, let index = tabs.firstIndex(where: { $0.path == target }) else { return }
        if focusSession?.note == target { exitFocus(restore: false) }
        application?.cancelTabDrags(in: self, path: target)
        if tabs[index].loading { closingTabs.insert(target); return }
        guard let document = tabs[index].document else { removeTab(target); return }
        guard !closingTabs.contains(target) else { return }
        closingTabs.insert(target)
        closeTabWhenPersisted(target, document, epoch: epoch)
    }

    /// 只有最新正文至少落盘一处后才移除标签；失败时保留标签和可编辑状态。
    private func closeTabWhenPersisted(_ target: String, _ document: NoteDocument, epoch: UUID) {
        document.setClosingTab(true)
        Task { [weak self] in
            guard let self, self.epoch == epoch,
                  self.tabs.contains(where: { $0.document === document }) else { return }
            _ = document.commitPendingTableDraft(finishComposition: true)
            let persistence = await document.prepareToClose()
            // 重命名可能在等待持久化期间改掉路径；关闭请求以文档身份为准。
            guard self.epoch == epoch,
                  let index = self.tabs.firstIndex(where: { $0.document === document })
            else { return }
            let current = self.tabs[index].path
            if persistence != .unsaved {
                self.tabs[index].document?.stopForShutdown()
                self.removeTab(current)
                return
            }
            switch self.decideUnsaved([current], quitting: false) {
            case .retry:
                self.closingTabs.insert(current)
                self.closeTabWhenPersisted(current, document, epoch: epoch)
            case .discard: document.abandon(); self.removeTab(current)
            case .cancel: self.closingTabs.remove(current)
            }
        }
    }

    /// 关闭全部标签；保留标签页为空，所有目标都走同一套未保存保护。
    func closeAllTabs() {
        closeTabs(Set(tabs.map(\.path)), keeping: nil)
    }

    /// 关闭除 `path` 外所在分栏的其余标签；不影响其他分栏，保留标签页的文档与会话不被触碰。
    func closeOtherTabs(keeping path: String) {
        guard let sourcePane = pane(containing: path), sourcePane.tabPaths.count > 1 else { return }
        closeTabs(Set(sourcePane.tabPaths).subtracting([path]), keeping: path)
    }

    /// 批量关闭只在目标集合上操作：焦点、拖拽、关闭锁定与未保存提示都按目标筛选。
    private func closeTabs(_ requested: Set<String>, keeping keep: String?) {
        // 已在单页关闭流程里的标签不并入批量集合，避免两套持久化互相抢标签。
        let targets = requested.filter { path in
            tabs.contains(where: { $0.path == path }) && !closingTabs.contains(path)
        }
        guard !targets.isEmpty, !preparingClose else { return }
        preparingClose = true
        if let session = focusSession, targets.contains(session.note) { exitFocus(restore: false) }
        for path in targets { application?.cancelTabDrags(in: self, path: path) }
        // 已有正文的目标立即锁定；加载中的目标在决定完成后锁定，取消时不会误关。
        for tab in tabs where targets.contains(tab.path) && !tab.loading && tab.document != nil {
            closingTabs.insert(tab.path)
        }
        Task { [weak self] in await self?.finishClosingTabs(targets, keeping: keep) }
    }

    /// 逐一提交目标文档待落盘草稿并等待持久化；按文档身份追踪防重命名后新路径永久锁死在 `closingTabs`。
    private func finishClosingTabs(_ targets: Set<String>, keeping keep: String?) async {
        let requestEpoch = epoch
        var trackedDocs: [ObjectIdentifier: NoteDocument] = [:]
        var untrackedTargets: Set<String> = []
        for tab in tabs where targets.contains(tab.path) {
            if let doc = tab.document {
                let id = ObjectIdentifier(doc)
                trackedDocs[id] = doc
                closingDocumentIDs.insert(id)
                doc.setClosingTab(true)
            } else if !tab.loading {
                untrackedTargets.insert(tab.path)
            }
        }
        var committed = false
        defer {
            preparingClose = false
            if !committed {
                for (id, doc) in trackedDocs {
                    closingDocumentIDs.remove(id)
                    if let currentPath = tabs.first(where: { $0.document === doc })?.path {
                        closingTabs.remove(currentPath)
                    }
                    doc.setClosingTab(false)
                }
                closingTabs.subtract(targets)
            }
        }
        var pendingDocs = trackedDocs
        var waitingForLoad = Set<String>(tabs.lazy.filter { targets.contains($0.path) && $0.loading }.map(\.path))
        while true {
            let orderedTabs = tabs.filter { tab in
                guard let doc = tab.document else { return false }
                return pendingDocs[ObjectIdentifier(doc)] != nil
            }
            var unsaved: [(String, NoteDocument)] = []
            for tab in orderedTabs {
                guard epoch == requestEpoch, let document = tab.document else { return }
                let docID = ObjectIdentifier(document)
                closingDocumentIDs.insert(docID)
                trackedDocs[docID] = document
                document.setClosingTab(true)
                if tab.loading {
                    waitingForLoad.insert(tab.path)
                    continue
                }
                if document.mountedTextView?.tableEditor.commitDraftForTransition(finishComposition: true) == .rejected {
                    guard let currentPath = tabs.first(where: { $0.document === document })?.path else { return }
                    unsaved.append((currentPath, document))
                    continue
                }
                let persistence = await document.prepareToClose()
                guard epoch == requestEpoch,
                      let currentPath = tabs.first(where: { $0.document === document })?.path else {
                    return
                }
                if persistence == .unsaved { unsaved.append((currentPath, document)) }
            }
            if !unsaved.isEmpty {
                switch decideUnsaved(unsaved.map(\.0), quitting: false) {
                case .retry:
                    pendingDocs = Dictionary(uniqueKeysWithValues: unsaved.map { (ObjectIdentifier($0.1), $0.1) })
                    continue
                case .discard:
                    for (_, document) in unsaved { document.abandon() }
                case .cancel:
                    return
                }
            }
            // 等待其他标签落盘时，原先仍在加载的标签可能已挂载并收到输入。
            var newlyReady: [ObjectIdentifier: NoteDocument] = [:]
            for tab in tabs where waitingForLoad.contains(tab.path) && !tab.loading {
                waitingForLoad.remove(tab.path)
                if let doc = tab.document {
                    let id = ObjectIdentifier(doc)
                    newlyReady[id] = doc
                    trackedDocs[id] = doc
                    closingDocumentIDs.insert(id)
                    doc.setClosingTab(true)
                }
            }
            guard !newlyReady.isEmpty else { break }
            pendingDocs = newlyReady
        }
        var currentTargets = waitingForLoad.union(untrackedTargets)
        for (id, doc) in trackedDocs {
            closingDocumentIDs.remove(id)
            if let path = tabs.first(where: { $0.document === doc })?.path {
                currentTargets.insert(path)
            }
        }
        committed = true
        commitClosingTabs(currentTargets, keeping: keep)
    }

    /// 持久化完成后一次性移除目标；加载中的目标保留于原分栏，交给加载完成回调安全关闭。
    private func commitClosingTabs(_ targets: Set<String>, keeping keep: String?) {
        let previousFocusIdx = panes.firstIndex(where: { $0.id == focusedPaneID }) ?? 0
        var loading: Set<String> = []
        for tab in tabs where targets.contains(tab.path) {
            if tab.loading { loading.insert(tab.path) } else { tab.document?.stopForShutdown() }
        }
        let removed = targets.subtracting(loading)
        withPaneSync {
            tabs.removeAll { removed.contains($0.path) }
            closingTabs.subtract(targets)
            closingTabs.formUnion(loading)
            for idx in panes.indices {
                let oldPaths = panes[idx].tabPaths
                let oldSelectedIdx = panes[idx].selected.flatMap { oldPaths.firstIndex(of: $0) } ?? 0
                panes[idx].tabPaths.removeAll { removed.contains($0) }
                if let paneSel = panes[idx].selected, removed.contains(paneSel) {
                    if let keep, panes[idx].tabPaths.contains(keep) {
                        panes[idx].selected = keep
                    } else if panes[idx].tabPaths.isEmpty {
                        panes[idx].selected = nil
                    } else {
                        panes[idx].selected = panes[idx].tabPaths[min(oldSelectedIdx, panes[idx].tabPaths.count - 1)]
                    }
                }
            }
        }
        normalizePanes(preferredFocusIndex: previousFocusIdx)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
    }

    /// 批量准备关闭或切换知识库；先统一结束组合、提交表格草稿并冻结全部待检标签，全部完成后复核无新增脏修订。
    enum DocumentsCloseResult: Equatable { case ready, cancelled }
    func prepareDocumentsForClose() async -> DocumentsCloseResult {
        guard !preparingClose else { return .cancelled }
        preparingClose = true
        var frozenDocs: [ObjectIdentifier: NoteDocument] = [:]
        func freeze(_ doc: NoteDocument) {
            let id = ObjectIdentifier(doc)
            if frozenDocs[id] == nil {
                frozenDocs[id] = doc
                closingDocumentIDs.insert(id)
                doc.setClosingTab(true)
            }
        }
        defer {
            preparingClose = false
            for (id, doc) in frozenDocs {
                closingDocumentIDs.remove(id)
                let stillInClosingPaths = tabs.first(where: { $0.document === doc }).map { closingTabs.contains($0.path) } ?? false
                if !stillInClosingPaths {
                    doc.setClosingTab(false)
                }
            }
        }
        let requestEpoch = epoch
        // 顺序等待落盘前先统一冻结全部待检标签，防止慢盘后签等待期间前签接收新输入而漏存。
        for tab in tabs {
            if let document = tab.document { freeze(document) }
        }
        var checkedRevisions: [ObjectIdentifier: UInt64] = [:]
        while true {
            var unsaved: [(String, NoteDocument)] = []
            let snapshotTabs = tabs
            for tab in snapshotTabs {
                guard let document = tab.document else { continue }
                freeze(document)
                if document.mountedTextView?.tableEditor.commitDraftForTransition(finishComposition: true) == .rejected {
                    guard let currentPath = tabs.first(where: { $0.document === document })?.path else { return .cancelled }
                    unsaved.append((currentPath, document))
                    continue
                }
                let revisionBefore = document.revision
                let persistence = await document.prepareToClose()
                guard self.epoch == requestEpoch,
                      let currentPath = tabs.first(where: { $0.document === document })?.path
                else { return .cancelled }
                if persistence == .unsaved {
                    unsaved.append((currentPath, document))
                } else {
                    checkedRevisions[ObjectIdentifier(document)] = max(revisionBefore, document.revision)
                }
            }
            if unsaved.isEmpty {
                // 复核本轮保存期间无新增挂载标签、无未提交草稿且无修订前进。
                let needsAnotherPass = tabs.contains { tab in
                    guard let doc = tab.document else { return false }
                    let id = ObjectIdentifier(doc)
                    guard let checked = checkedRevisions[id] else { return true }
                    return doc.revision != checked || doc.mountedTextView?.tableEditor.hasUncommittedDraft == true
                }
                if needsAnotherPass {
                    for tab in tabs {
                        if let doc = tab.document { freeze(doc) }
                    }
                    continue
                }
                return .ready
            }
            switch decideUnsaved(unsaved.map(\.0), quitting: false) {
            case .retry: continue
            case .discard:
                for (_, document) in unsaved { document.abandon() }
                return .ready
            case .cancel: return .cancelled
            }
        }
    }

    /// 未保存文档的原生提示。测试通过 promptUnsaved 注入决策，避免弹窗阻塞。
    func decideUnsaved(_ notes: [String], quitting: Bool) -> UnsavedDecision {
        if let promptUnsaved { return promptUnsaved(notes, quitting) }
        return Self.decideUnsavedAlert(notes, quitting: quitting)
    }

    /// 静态未保存确认弹窗入口（供主窗与独立轻量窗共享，避免为弹框临时构造 `Workspace()`）。
    static func decideUnsavedAlert(_ notes: [String], quitting: Bool) -> UnsavedDecision {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = L10n.string("Some notes could not be saved")
        alert.informativeText = L10n.string("These notes could not be written to the note file or to a recovery draft. Retry after fixing the problem, or discard their changes.")
            + "\n\n" + Self.noteList(notes)
        alert.addButton(withTitle: L10n.string("Retry Save"))
        alert.addButton(withTitle: L10n.string(quitting ? "Discard Changes and Quit" : "Discard Changes and Close"))
        alert.buttons[1].hasDestructiveAction = true
        alert.addButton(withTitle: L10n.string("Cancel"))
        switch alert.runModal() {
        case .alertFirstButtonReturn: return .retry
        case .alertSecondButtonReturn: return .discard
        default: return .cancel
        }
    }
    static func noteList(_ notes: [String]) -> String {
        let limit = 5
        var lines = notes.prefix(limit).map { "• \($0)" }
        if notes.count > limit { lines.append(L10n.string("…and %@ more", notes.count - limit)) }
        return lines.joined(separator: "\n")
    }

    private func removeTab(_ target: String) {
        guard let index = tabs.firstIndex(where: { $0.path == target }) else { return }
        let previousFocusIdx = panes.firstIndex(where: { $0.id == focusedPaneID }) ?? 0
        withPaneSync {
            tabs.remove(at: index)
            closingTabs.remove(target)
            if let paneIndex = panes.firstIndex(where: { $0.tabPaths.contains(target) }) {
                let removedInPane = panes[paneIndex].tabPaths.firstIndex(of: target) ?? 0
                panes[paneIndex].tabPaths.removeAll { $0 == target }
                if panes[paneIndex].selected == target {
                    let remaining = panes[paneIndex].tabPaths
                    panes[paneIndex].selected = remaining.isEmpty
                        ? nil
                        : remaining[min(removedInPane, remaining.count - 1)]
                }
            }
        }
        normalizePanes(preferredFocusIndex: previousFocusIdx)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
    }

    /// 重命名成功后的本窗口迁移：标签路径、选中状态、视图记录与文档会话
    /// 一次性搬到新路径；文件树与搜索索引由 VaultContext 同步。
    @discardableResult
    func applyRename(oldPath: String, entry: TreeEntry) -> [Task<Void, Never>] {
        let prefix = entry.directory ? oldPath + "/" : nil
        func remap(_ path: String) -> String {
            if path == oldPath { return entry.path }
            if let prefix, path.hasPrefix(prefix) {
                return entry.path + "/" + path.dropFirst(prefix.count)
            }
            return path
        }
        // 旧路径的专注会话会持续写旧缓存并持有已迁移文档，先退出再搬标签。
        if let session = focusSession,
           session.note == oldPath || prefix.map({ session.note.hasPrefix($0) }) == true {
            exitFocus(restore: false)
        }
        var relocations: [Task<Void, Never>] = []
        withPaneSync {
            for index in tabs.indices {
                let old = tabs[index].path
                let newPath = remap(old)
                guard newPath != old else { continue }
                if tabs[index].loading {
                    // 加载中的占位标签作废旧请求，按新路径重新加载。
                    loadTasks.removeValue(forKey: old)?.cancel()
                    loads.removeValue(forKey: old)
                    tabs[index].path = newPath
                    load(newPath)
                } else {
                    tabs[index].path = newPath
                    if let document = tabs[index].document {
                        let root = root ?? ""
                        relocations.append(Task { await document.relocate(root: root, to: newPath) })
                    }
                }
                if selected == old { selected = newPath }
            }
            for idx in panes.indices {
                panes[idx].tabPaths = panes[idx].tabPaths.map(remap)
                if let paneSelected = panes[idx].selected {
                    panes[idx].selected = remap(paneSelected)
                }
            }
        }
        // 未打开标签的视图记录、待定位与关闭中路径也必须按精确/前缀一起搬家。
        func remapKeys<T>(_ values: inout [String: T]) {
            var next: [String: T] = [:]
            next.reserveCapacity(values.count)
            for (key, value) in values { next[remap(key)] = value }
            values = next
        }
        remapKeys(&restoredViews)
        remapKeys(&pendingSearchReveals)
        closingTabs = Set(closingTabs.map(remap))
        if let focus = folderSelection, focus == oldPath || prefix.map({ focus.hasPrefix($0) }) == true {
            folderSelection = remap(focus)
        }
        savePaneState()
        scheduleSessionSave()
        return relocations
    }

    /// 移到废纸篓流程专用：会话已由调用方停止，直接移除标签，不触发未保存提示。
    func discardTabForTrash(_ path: String) {
        guard let index = tabs.firstIndex(where: { $0.path == path }) else { return }
        if let document = tabs[index].document,
           focusSession?.note == path || focusSession?.document === document {
            exitFocus(restore: false)
        }
        if let document = tabs[index].document { document.abandon() }
        loadTasks.removeValue(forKey: path)?.cancel()
        loads.removeValue(forKey: path)
        let previousFocusIdx = panes.firstIndex(where: { $0.id == focusedPaneID }) ?? 0
        withPaneSync {
            tabs.remove(at: index)
            closingTabs.remove(path)
            if let paneIndex = panes.firstIndex(where: { $0.tabPaths.contains(path) }) {
                let removedInPane = panes[paneIndex].tabPaths.firstIndex(of: path) ?? 0
                panes[paneIndex].tabPaths.removeAll { $0 == path }
                if panes[paneIndex].selected == path {
                    let remaining = panes[paneIndex].tabPaths
                    panes[paneIndex].selected = remaining.isEmpty
                        ? nil
                        : remaining[min(removedInPane, remaining.count - 1)]
                }
            }
        }
        normalizePanes(preferredFocusIndex: previousFocusIdx)
        pendingSearchReveals.removeValue(forKey: path)
        syncFocusDiagramMenu()
        syncTerminalMenuStateIfActive()
        savePaneState()
        scheduleSessionSave()
    }

    @ObservationIgnored private var closingDocumentIDs: Set<ObjectIdentifier> = []
    @ObservationIgnored var closingTabs: Set<String> = [] {
        didSet {
            for tab in tabs where oldValue.contains(tab.path) != closingTabs.contains(tab.path) {
                if let doc = tab.document {
                    let shouldClose = closingTabs.contains(tab.path) || closingDocumentIDs.contains(ObjectIdentifier(doc))
                    doc.setClosingTab(shouldClose)
                }
            }
        }
    }
    @ObservationIgnored var preparingClose = false
    @ObservationIgnored private var toggleTask: Task<Void, Never>?
    @ObservationIgnored private var focusEditorTask: Task<Void, Never>?
    /// 专注模式覆盖编辑区；正文表面保持原样以便退出时精确恢复。
    var focusSession: DiagramFocusSession?
    /// 专注模式里折叠节点后同步回正文：只递增令牌，由正文视图自行重排。
    var diagramRefreshToken = 0

    func bind(_ document: NoteDocument) {
        document.onSaved = { [weak self, weak document] in
            guard let self, let document else { return }
            if let path = self.tabs.first(where: { $0.document === document })?.path {
                self.context?.refreshSavedNote(path)
            }
        }
        document.onOutlineReady = { [weak self] in self?.revealPendingLinkHeading() }
        document.onCopy = { [weak self, weak document] copy in
            guard let self else { return }
            if document?.isStandalone == true {
                Task { @MainActor [weak self] in
                    await self?.application?.openExternalPath(copy)
                }
            } else {
                self.openNote(copy)
            }
        }
        document.onDiagramAvailabilityChange = { [weak self, weak document] in
            guard let self, document === self.current?.document else { return }
            self.syncFocusDiagramMenu()
        }
    }

    /// SwiftUI 的 CommandMenu 不随图块异步排版或专注会话变化重建；显式同步原生菜单项。
    /// 只有当前活跃窗口能写全局菜单，背景窗口的排版完成不能覆盖前台状态。
    func syncFocusDiagramMenu() {
        if let application, application.active?.workspace !== self { return }
        FocusMenuState.setEnabled(canFocusDiagram)
    }

    /// 转移不停止文档队列，也不按路径重新载入。原生编辑表面携带正文与撤销栈。
    func takeTab(_ path: String) -> NoteTab? {
        guard let tab = tabs.first(where: { $0.path == path }), !tab.loading,
              let document = tab.document, !document.marked, !closingTabs.contains(path), !preparingClose else { return nil }
        if focusSession?.note == path { exitFocus(restore: false) }
        if let coordinator = document.viewOwner as? NoteText.EditorCoordinator {
            document.transferredEditor = coordinator.host?.take()
        } else if let coordinator = document.viewOwner as? ReadingText.Coordinator {
            coordinator.detach()
        }
        pendingSearchReveals.removeValue(forKey: path)
        removeTab(path)
        return tab
    }

    var textView: DiagramTextView? { current?.document?.mountedTextView }

    var canAlignTableSource: Bool {
        guard let document = current?.document, !document.reading else { return false }
        return document.isMarkdown
    }

    var canToggleSourceMode: Bool {
        guard let document = current?.document else { return false }
        return document.isMarkdown
    }

    var isCurrentSourceMode: Bool {
        guard let document = current?.document, document.isMarkdown else { return false }
        return document.sourceMode
    }

    /// 菜单与快捷键共用一条队列：较早的切换完成后才开始下一次，第二次不会读到过渡中的表面。
    func toggleView() {
        if focusSession != nil { exitFocus(restore: false) }
        enqueueViewSwitch { [weak self] in await self?.toggleCurrentView() }
    }

    /// 类 Typora 源码模式切换（⌘/）：编辑态与阅读态均保持当前读写维度独立切换（阅读态切换为只读源码查看，不强制切入编辑），非 Markdown 忽略。
    func toggleSourceMode() {
        guard canToggleSourceMode else { return }
        if focusSession != nil { exitFocus(restore: false) }
        enqueueViewSwitch { [weak self] in await self?.toggleCurrentSourceMode() }
    }

    private func captureReadingAnchor(from view: DiagramTextView, into document: NoteDocument) {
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

    private func captureSourceSurfaceAnchor(from view: DiagramTextView, into document: NoteDocument) {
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
        guard let document = current?.document, document.isMarkdown else { return }
        if document.marked { return }
        let next = !document.sourceMode
        if document.reading {
            if next {
                if let view = textView, view.readingCoordinator != nil {
                    captureReadingAnchor(from: view, into: document)
                }
                if document.initialSourceStyles == nil {
                    document.initialSourceStyles = SourceStyling.request(document.io, since: .max, force: true)
                }
            } else if let view = textView, !view.isReading {
                guard !view.compositionActive, !view.hasMarkedText() else { return }
                captureSourceSurfaceAnchor(from: view, into: document)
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

    /// 阅读面双击或点击图节点/边切入编辑：先同步焦点分栏，再与 ⌘E 共用同一条队列、锚点状态、会话保存与聚焦。
    func switchToEditing(
        document: NoteDocument,
        anchor: Int,
        selectionLength: Int,
        viewportOffset: CGFloat? = nil,
        entryTarget: EditingEntryTarget = .prose
    ) {
        if let ownerTab = tabs.first(where: { $0.document === document }),
           let ownerPane = pane(containing: ownerTab.path) {
            focusPane(ownerPane.id, selecting: ownerTab.path, savePrevious: true)
        }
        enqueueViewSwitch { [weak self] in
            await self?.enterEditing(
                document,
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
        _ document: NoteDocument,
        anchor: Int,
        selectionLength: Int,
        viewportOffset: CGFloat?,
        entryTarget: EditingEntryTarget
    ) async {
        guard current?.document === document, !document.marked else { return }
        document.sourceAnchor = anchor
        document.sourceSelectionLength = selectionLength
        document.sourceAnchorViewportOffset = viewportOffset
        document.pendingEditingEntryTarget = entryTarget
        if document.reading {
            if document.initialSourceStyles == nil {
                document.initialSourceStyles = SourceStyling.request(document.io, since: .max, force: true)
            }
            document.reading = false
            scheduleSessionSave()
        }
        focusEditor(document)
    }
    func toggleCurrentView() async {
        guard let document = current?.document else { return }
        document.pendingEditingEntryTarget = nil
        if !document.reading,
           let editing = textView.flatMap({ $0.isReading ? nil : $0 }),
           editing.tableEditor.isActive {
            _ = document.commitPendingTableDraft(finishComposition: true)
        }
        guard !document.marked else { return }
        #if DEBUG && HORTUS_DEBUG_INSPECTION
        let entryView = AnchorInspection.isActive ? textView : nil
        if let entryView {
            AnchorInspection.record("toggle_enter", AnchorInspection.snapshot(entryView, document: document))
        }
        #endif
        if document.reading {
            let preservedOffset = document.sourceAnchorViewportOffset
            if let view = textView, let coordinator = view.readingCoordinator {
                if coordinator.revealPending {
                    // 阅读表面前一次切态锚点尚未落地：沿用未落地的原锚点与像素偏移，防止快按 ⌘E 丢失偏移。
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
                        // 无选区且视口在文末：保留 EOF；显式选区仍按选区映射。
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
                    #if DEBUG && HORTUS_DEBUG_INSPECTION
                    if AnchorInspection.isActive {
                        var details = AnchorInspection.snapshot(view, document: document)
                        details["sample_position"] = position ?? NSNotFound
                        details["selected_location"] = selected.location
                        details["selected_length"] = selected.length
                        details["mapped_source"] = mapped ?? NSNotFound
                        details["at_bottom"] = coordinator.atDocumentBottom()
                        AnchorInspection.record("toggle_reading_anchor", details)
                    }
                    #endif
                }
            } else {
                #if DEBUG && HORTUS_DEBUG_INSPECTION
                if AnchorInspection.isActive {
                    AnchorInspection.record("toggle_reading_unavailable",
                                            AnchorInspection.snapshot(textView, document: document))
                }
                #endif
            }
            if document.initialSourceStyles == nil {
                document.initialSourceStyles = SourceStyling.request(document.io, since: .max, force: true)
            }
        } else {
            let preservedOffset = document.sourceAnchorViewportOffset
            // 只接受真正的编辑表面；过渡中仍挂载的阅读面使用显示坐标，不能写进源码锚点。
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
                    // 编辑表面初始锚点仍在等待首轮样式/排版落地：沿用未落地的原锚点与像素偏移。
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
            #if DEBUG && HORTUS_DEBUG_INSPECTION
            if AnchorInspection.isActive {
                var details = AnchorInspection.snapshot(editing ?? entryView ?? textView, document: document)
                details["chosen_source"] = document.sourceAnchor
                details["editing_surface"] = editing != nil
                AnchorInspection.record("toggle_editing_anchor", details)
            }
            #endif
            await document.saveNow()
            guard !document.dirty, document.issue != .saveFailed, document.issue != .conflict else { return }
        }
        document.reading.toggle(); scheduleSessionSave()
        #if DEBUG && HORTUS_DEBUG_INSPECTION
        if AnchorInspection.isActive {
            AnchorInspection.record("toggle_exit", AnchorInspection.snapshot(textView, document: document))
        }
        #endif
        if !document.reading { focusEditor(document) }
    }
    /// 视图切换后编辑表面在下一轮渲染才出现；每窗仅保留单一可取消聚焦请求并复核当前活跃文档未变。
    func focusEditor(_ document: NoteDocument) {
        focusEditorTask?.cancel()
        focusEditorTask = nil
        guard let app = NSApp, let window = app.keyWindow ?? app.mainWindow else { return }
        let expectedPaneID = focusedPaneID
        focusEditorTask = Task { @MainActor [weak self, weak document] in
            defer { self?.focusEditorTask = nil }
            for _ in 0..<80 {
                guard !Task.isCancelled, let self, let document else { return }
                guard !document.reading,
                      app.keyWindow === window,
                      self.focusedPaneID == expectedPaneID,
                      self.current?.document === document else { return }
                if let view = document.mountedTextView, !view.isReading, view.window === window {
                    if view.tableEditor.isActive { return }
                    if view.isEditable, window.makeFirstResponder(view) { return }
                }
                do { try await Task.sleep(for: .milliseconds(10)) } catch { return }
            }
        }
    }
    func saveCurrent() {
        if let document = current?.document {
            document.mountedTextView?.tableEditor.commitCurrentCellIfPossible()
            Task { await document.saveNow() }
        }
    }
    func saveAllDocuments() async {
        for document in tabs.compactMap(\.document) {
            document.mountedTextView?.tableEditor.commitCurrentCellIfPossible()
            await document.saveNow()
        }
    }

    func rememberDiagram(note: String, block: UInt32, collapsed: [String]) {
        guard let core, let root else { return }
        saves.async {
            do { try core.rememberDiagram(vault: root, note: note, block: block, collapsed: collapsed) }
            catch { DispatchQueue.main.async { self.error = L10n.error(error) } }
        }
    }

    /// 专注模式折叠后立刻落缓存，正文随后的重排才能读到同一状态。
    func rememberDiagramNow(note: String, block: UInt32, collapsed: [String]) {
        guard let core, let root else { return }
        do { try core.rememberDiagram(vault: root, note: note, block: block, collapsed: collapsed) }
        catch { self.error = L10n.error(error) }
    }

    func rememberDiagramFocus(note: String, block: UInt32, scale: Double, x: Double, y: Double) {
        guard let core, let root else { return }
        saves.async {
            do {
                try core.rememberDiagramFocus(vault: root, note: note, block: block,
                                             scale: scale, offsetX: x, offsetY: y)
            } catch { DispatchQueue.main.async { self.error = L10n.error(error) } }
        }
    }

    /// 光标所在图块优先；否则取阅读视图里视口内的首个图块。
    func focusTarget() -> NoteDiagram? {
        guard let document = current?.document, let view = document.mountedTextView else { return nil }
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

    /// 菜单启用只看可观察状态：图块排版完成或已处于专注模式。
    var canFocusDiagram: Bool { focusSession != nil || current?.document?.hasPreparedDiagrams == true }

    func enterFocus(block ordinal: UInt32) {
        guard focusSession == nil, let document = current?.document, let path = selected,
              let view = document.mountedTextView else { return }
        let vault: String
        var initial: DiagramFocus?
        if let root, !document.isStandalone {
            vault = root
            if let core { initial = try? core.diagramFocus(vault: vault, note: path, block: ordinal) }
        } else if document.isStandalone {
            vault = ""
        } else {
            return
        }
        focusSession = DiagramFocusSession(
            note: path, vault: vault, ordinal: ordinal, document: document,
            reading: document.reading,
            selection: view.selectedRanges.first?.rangeValue ?? NSRange(location: 0, length: 0),
            scroll: view.enclosingScrollView?.contentView.bounds.origin ?? .zero,
            initial: initial)
        syncFocusDiagramMenu()
    }

    func toggleFocusMode() {
        if focusSession != nil { exitFocus() } else if let target = focusTarget() { enterFocus(block: target.ordinal) }
    }

    /// 退出专注模式；正文从未被改动，只恢复进入前的滚动位置与选区。
    func exitFocus(restore: Bool = true) {
        guard let session = focusSession else { return }
        focusSession = nil
        syncFocusDiagramMenu()
        guard restore, session.document === current?.document else { return }
        let document = session.document
        let expectedEpoch = epoch
        let expectedContext = context
        Task { @MainActor [weak self, weak document] in
            await Task.yield()
            guard let self, let document,
                  self.epoch == expectedEpoch,
                  self.context === expectedContext,
                  self.focusSession == nil,
                  self.current?.document === document,
                  let view = document.mountedTextView else { return }
            if let scroll = view.enclosingScrollView {
                scroll.contentView.scroll(to: session.scroll)
                scroll.reflectScrolledClipView(scroll.contentView)
            }
            if !document.reading {
                let limit = view.sourceUTF16Length
                let loc = min(max(0, session.selection.location), limit)
                let len = min(max(0, session.selection.length), limit - loc)
                view.setSelectedRange(NSRange(location: loc, length: len))
            }
            view.window?.makeFirstResponder(view)
        }
    }

    /// 专注模式内 ⌘-点击：退出覆盖层并切到编辑视图选中源码。
    func jumpFromFocus(range: NSRange) {
        guard let session = focusSession else { return }
        exitFocus(restore: false)
        if session.document.reading {
            switchToEditing(document: session.document, anchor: range.location, selectionLength: range.length)
        } else {
            revealEditing(document: session.document, range: range)
        }
    }

    private func revealEditing(document: NoteDocument, range: NSRange) {
        let expectedEpoch = epoch
        let expectedContext = context
        Task { @MainActor [weak self, weak document] in
            for _ in 0..<80 {
                guard let self, let document,
                      self.epoch == expectedEpoch,
                      self.context === expectedContext,
                      self.current?.document === document,
                      !document.reading else { return }
                if let view = document.mountedTextView, !view.isReading, view.window != nil {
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

    func refreshDiagramBodies() { diagramRefreshToken &+= 1 }

    func scheduleSessionSave() { application?.scheduleSessionSave() }

    func sessionViews() -> [String: String] {
        Dictionary(uniqueKeysWithValues: tabs.map { tab in
            (tab.path, tab.document.map { $0.reading ? "reading" : "editing" } ?? restoredViews[tab.path] ?? defaultView)
        })
    }

    /// 退出第一阶段：等待所有文档把最新正文写到笔记或恢复稿。
    /// 仅豁免用户已确认放弃的 `(文档身份, 修订)` 项；取消退出后界面仍可继续工作。
    func prepareShutdown(
        exemptedRevisions: [ObjectIdentifier: UInt64] = [:],
        completion: @escaping @Sendable ([String]) -> Void
    ) {
        for document in tabs.compactMap(\.document) where exemptedRevisions[ObjectIdentifier(document)] != document.revision {
            _ = document.commitPendingTableDraft(finishComposition: true)
        }
        let documents = tabs.compactMap { tab -> (path: String, io: DocumentIO, noteWrite: Bool)? in
            guard let doc = tab.document else { return nil }
            if exemptedRevisions[ObjectIdentifier(doc)] == doc.revision { return nil }
            return (path: tab.path, io: doc.io, noteWrite: !doc.marked)
        }
        guard !documents.isEmpty else { completion([]); return }
        Self.settleDocuments(documents, completion: completion)
    }

    /// 在非 MainActor 上下文收集结果：块本身带隔离信息时，进入保存队列就会触发运行时检查。
    nonisolated private static func settleDocuments(
        _ documents: [(path: String, io: DocumentIO, noteWrite: Bool)],
        completion: @escaping @Sendable ([String]) -> Void
    ) {
        let unsaved = UnsavedNotes()
        let group = DispatchGroup()
        for document in documents {
            group.enter()
            document.io.queue.async {
                if document.io.prepareForCloseOnQueue(noteWrite: document.noteWrite).persistence == .unsaved {
                    unsaved.append(document.path)
                }
                group.leave()
            }
        }
        // terminateLater 的嵌套循环不调度 MainActor 任务；RunLoop 源仍会执行。
        group.notify(queue: .global(qos: .userInitiated)) {
            let paths = unsaved.values
            RunLoop.main.perform(inModes: [.common]) {
                MainActor.assumeIsolated { completion(paths) }
            }
        }
    }

    /// 退出第二阶段：文档已确认持久化后才做不可逆清理。
    /// 布局与会话用与常规保存相同的完整入口一次写入。
    func beginShutdownCleanup(completion: @escaping @Sendable () -> Void) {
        epoch = UUID()
        quickOpenTask?.cancel(); searchTask?.cancel(); searchCancellation?.cancel()
        for document in tabs.compactMap(\.document) { document.stopForShutdown() }
        let group = DispatchGroup()
        group.enter()
        terminals.stopForShutdown { group.leave() }
        group.enter()
        agentPanel.stopForShutdown { group.leave() }
        Self.drainStateWrites(queue: saves, group: group, completion: completion)
    }

    nonisolated private static func drainStateWrites(queue: DispatchQueue, group: DispatchGroup,
                                                     completion: @escaping @Sendable () -> Void) {
        queue.async { group.wait(); completion() }
    }

    /// 用户明确放弃退出：清理这些文档的恢复稿后再让进程结束。
    func abandonDocuments(_ paths: [String], completion: @escaping @MainActor @Sendable () -> Void) {
        let documents = tabs.filter { paths.contains($0.path) }.compactMap(\.document)
        guard !documents.isEmpty else { completion(); return }
        let group = DispatchGroup()
        for document in documents {
            document.stopForShutdown()
            let session = document.io.session
            group.enter()
            document.io.queue.async {
                _ = try? session.recover(restore: false)
                group.leave()
            }
        }
        group.notify(queue: .main) { MainActor.assumeIsolated { completion() } }
    }

    func treeDidDraw() {
        guard !entries.isEmpty else { return }
        let elapsed = openedAt.duration(to: .now).components
        let milliseconds = Double(elapsed.seconds) * 1000 + Double(elapsed.attoseconds) / 1e15
        if firstDrawMilliseconds == nil { firstDrawMilliseconds = milliseconds }
        if !scanning, scanDisplayMilliseconds == nil { scanDisplayMilliseconds = milliseconds }
    }
}
