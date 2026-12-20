import AppKit
import SwiftUI
import HortusCore

@Observable @MainActor
final class WindowRecord: @MainActor Identifiable {
    var id: String
    let workspace: Workspace
    let layout: Layout
    weak var window: NSWindow?
    @ObservationIgnored var delegate: VaultWindowDelegate?
    @ObservationIgnored var focusGuard: ToolbarFocusGuard?
    var closing = false
    var restoredFrame: WindowFrame?
    var lastUsed: UInt64 = 0
    var lastVisible: [String: Bool] = [:]

    init(id: String = UUID().uuidString, layout: Layout, userDefaults: UserDefaults = .standard) {
        self.id = id
        self.layout = layout
        workspace = Workspace(userDefaults: userDefaults)
    }
}

/// 应用唯一的库注册表、布局排布与完整会话写入者。
@Observable @MainActor
final class ApplicationWorkspace {
    var records: [WindowRecord] = []
    var standaloneRecords: [StandaloneDocumentController] = []
    var contexts: [String: VaultContext] = [:]
    var recent: [VaultState] = []
    @ObservationIgnored private var recentSuppressedRoots: Set<String> = []
    var activeID: String?
    var keyStandaloneID: String?
    var hasKeyWindow = false
    /// 只有真实激活文件夹会话（常规启动、打开文件夹、升格或 Dock 重开）后才允许持久化 `session.toml` 与 `layout.toml`。
    private(set) var isFolderSessionActive = false
    var restorationDiagnostics: [String] = []
    /// 最新默认模板：只有静态工具、尺寸和终端占位；新窗口从这里实例化。
    private(set) var layoutTemplate: LayoutState?
    @ObservationIgnored private var activation: UInt64 = 0
    @ObservationIgnored var tabDrags: [UUID: (TabDragPayload, NoteDocument)] = [:]
    #if DEBUG
    @ObservationIgnored var tabDragTrace: [String] = []
    #endif
    private var bootstrapID: String = ""
    var ready = false
    private(set) var recoveredSessions = 0
    nonisolated static let showToolbarLabelsDefaultsKey = "HortusShowToolbarLabels"
    nonisolated static let showFormatToolbarDefaultsKey = "HortusShowFormatToolbar"

    var fontSize = 15.0
    var bodyFont: String?
    var codeFont: String?
    var terminalFont: String?
    var defaultView = "reading"
    /// Finder 同款顶栏控件下方文字标签开关（默认关闭，仅图标态）；通过 macOS `UserDefaults` 持久化。
    var showToolbarLabels = false
    /// 底部 Markdown 格式工具栏用户显隐开关（缺省开启 `true`）；通过 macOS `UserDefaults` 持久化，主窗与单文件窗同步。
    var showFormatToolbar = true
    var agentProfiles: [StructuredAgentProfileInfo] = []
    var agentDefaultProfile: String?
    var preferredSettingsTab: SettingsModel.Tab?
    @ObservationIgnored var revealInFinderHandler: (URL) -> Void = {
        NSWorkspace.shared.activateFileViewerSelecting([$0])
    }
    @ObservationIgnored var openSettingsHandler: (() -> Void)?
    var defaultVisible: [String: Bool] = ["left": true, "right": true]
    var latestSize: [Region: CGFloat] = [.left: Layout.defaultSidebarWidth, .right: Layout.defaultSidebarWidth]
    @ObservationIgnored var core: WorkspaceCore?
    /// 主窗展示请求发出后即视为存活，直到关窗。
    @ObservationIgnored var mainWindowPresented = false
    @ObservationIgnored var showMainWindow: (() -> Void)?
    @ObservationIgnored var showWindow: ((String) -> Void)?
    @ObservationIgnored var showStandaloneWindow: ((String) -> Void)?
    /// 测试注入单文件打开错误提示回调；生产环境使用原生 `NSAlert`。
    @ObservationIgnored var presentOpenAlert: (([(path: String, message: String)]) -> Void)?
    @ObservationIgnored var promptActiveTasks: ((ActiveTasksSummary, ActiveTasksCloseAction) -> Bool)?
    @ObservationIgnored var inspectionInProgress = false
    @ObservationIgnored private(set) var coreBootstrapped = false
    @ObservationIgnored private(set) var layoutLoadDegraded = false
    @ObservationIgnored private(set) var sessionLoadDegraded = false
    @ObservationIgnored private var sessionDirty = false
    @ObservationIgnored private var agentSessionsRecovered = false
    @ObservationIgnored private var bootstrapTask: Task<Void, Never>?
    @ObservationIgnored private var started = false
    @ObservationIgnored private var restoring = false
    @ObservationIgnored private var layoutDirty = false
    @ObservationIgnored private var sessionTask: Task<Void, Never>?
    @ObservationIgnored private var layoutTask: Task<Void, Never>?
    @ObservationIgnored private let saves = DispatchQueue(label: "app.hortus.session")
    @ObservationIgnored private var opening: Task<Void, Never>?
    @ObservationIgnored private var inspectionLaunch = false
    @ObservationIgnored private let openFilePanelDelegate = OpenFilePanelDelegate()
    @ObservationIgnored let userDefaults: UserDefaults

    init(userDefaults: UserDefaults = .standard) {
        self.userDefaults = userDefaults
        showToolbarLabels = userDefaults.bool(forKey: Self.showToolbarLabelsDefaultsKey)
        if userDefaults.object(forKey: Self.showFormatToolbarDefaultsKey) == nil {
            showFormatToolbar = true
        } else {
            showFormatToolbar = userDefaults.bool(forKey: Self.showFormatToolbarDefaultsKey)
        }
        records = [WindowRecord(layout: Layout(userDefaults: userDefaults), userDefaults: userDefaults)]
        activeID = records[0].id
        bootstrapID = records[0].id
    }

    var initial: WindowRecord { records[0] }
    var active: WindowRecord? {
        let focused = activeID
        if let window = NSApp?.keyWindow, let record = records.first(where: { $0.window === window }) { return record }
        return records.first { $0.id == focused } ?? records.first
    }
    var activeStandalone: StandaloneDocumentController? {
        if let window = NSApp?.keyWindow {
            if let standalone = standaloneRecords.first(where: { $0.window === window }) {
                return standalone
            }
            if records.contains(where: { $0.window === window }) {
                return nil
            }
        }
        guard let keyStandaloneID else { return nil }
        return standaloneRecords.first { $0.id == keyStandaloneID }
    }
    var liveFolderRecordsByRecency: [WindowRecord] {
        records
            .filter { !$0.closing && $0.workspace.root != nil }
            .sorted { $0.lastUsed > $1.lastUsed }
    }
    var hasLiveFolderWindow: Bool {
        mainWindowPresented || records.contains { !$0.closing && ($0.window != nil || $0.workspace.root != nil) }
    }
    var hasAnyOpenWindow: Bool {
        hasLiveFolderWindow || !standaloneRecords.isEmpty
    }
    /// 应用级未保存提示的唯一宿主：当前活跃窗口的库；提示本身不绑定具体窗口。
    var terminationHost: Workspace { active?.workspace ?? initial.workspace }
    var skipsActiveTaskPrompts: Bool { inspectionLaunch || inspectionInProgress }

    var activeTasks: ActiveTasksSummary {
        records.reduce(into: ActiveTasksSummary()) { result, record in
            let tasks = record.workspace.activeTasks
            result.activeAgents += tasks.activeAgents
            result.activeTerminals += tasks.activeTerminals
        }
    }

    func confirmActiveTasks(_ summary: ActiveTasksSummary, action: ActiveTasksCloseAction, host: Workspace) -> Bool {
        if summary.isEmpty || skipsActiveTaskPrompts { return true }
        if let promptActiveTasks { return promptActiveTasks(summary, action) }
        return host.confirmActiveTasks(summary, action: action)
    }

    func record(_ id: String?) -> WindowRecord? {
        records.first { $0.id == (id ?? bootstrapID) }
    }

    func standaloneRecord(_ id: String?) -> StandaloneDocumentController? {
        guard let id else { return nil }
        return standaloneRecords.first { $0.id == id }
    }

    func existingStandaloneRecord(displayPath: String, canonicalPath: String?) -> StandaloneDocumentController? {
        standaloneRecords.first { controller in
            guard !controller.closing else { return false }
            if controller.displayPath == displayPath { return true }
            if let canonicalPath,
               controller.canonicalPath == canonicalPath || controller.document.canonicalPath == canonicalPath {
                return true
            }
            return false
        }
    }

    func existingFolderWindow(matchingDirectory path: String) -> WindowRecord? {
        let canonical = StandalonePathFormatting.realPath(for: path)
            ?? URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
        return mostRecentWindow(root: canonical)
    }

    /// 初始化共享内核与只读配置（不恢复文件夹窗口、不激活文件夹会话持久化、不写磁盘）。
    /// `layout.toml`、`session.toml` 与各项设置彼此独立读取：任意单项损坏仅记录非阻断诊断并回退内存默认值，
    /// 绝不中断 `configure(self.initial)` 与 `coreBootstrapped = true`，也绝不立即覆写磁盘原文件。
    func bootstrapCoreIfNeeded(core providedCore: WorkspaceCore? = nil) async {
        if coreBootstrapped { return }
        if let task = bootstrapTask {
            await task.value
            return
        }
        let task = Task { [weak self] in
            guard let self else { return }
            let service: WorkspaceCore
            do {
                if let existing = self.core {
                    service = existing
                } else if let providedCore {
                    service = providedCore
                } else {
                    service = try await Task.detached { try WorkspaceCore() }.value
                }
            } catch {
                self.initial.workspace.error = L10n.error(error)
                return
            }
            self.core = service

            let loaded = await Task.detached {
                (
                    layout: Result<String?, Error> { try service.layoutJson() },
                    session: Result<String, Error> { try service.sessionJson() },
                    fontSize: Result<Double, Error> { try service.fontSize() },
                    defaultView: Result<String, Error> { try service.defaultView() },
                    bodyFont: Result<String?, Error> { try service.bodyFont() },
                    codeFont: Result<String?, Error> { try service.codeFont() },
                    terminalFont: Result<String?, Error> { try service.terminalFont() },
                    editable: try? service.editableConfigStructured()
                )
            }.value

            switch loaded.fontSize {
            case let .success(size):
                self.fontSize = size
            case let .failure(error):
                self.recordDiagnostic("Hortus startup: font_size fallback to default (\(error))")
            }
            switch loaded.defaultView {
            case let .success(view):
                self.defaultView = view
            case let .failure(error):
                self.recordDiagnostic("Hortus startup: default_view fallback to default (\(error))")
            }
            switch loaded.bodyFont {
            case let .success(font):
                self.bodyFont = font
            case let .failure(error):
                self.recordDiagnostic("Hortus startup: body_font fallback to default (\(error))")
            }
            switch loaded.codeFont {
            case let .success(font):
                self.codeFont = font
            case let .failure(error):
                self.recordDiagnostic("Hortus startup: code_font fallback to default (\(error))")
            }
            switch loaded.terminalFont {
            case let .success(font):
                self.terminalFont = font
            case let .failure(error):
                self.recordDiagnostic("Hortus startup: terminal_font fallback to default (\(error))")
            }
            if let editable = loaded.editable {
                self.agentProfiles = editable.agentProfiles
                self.agentDefaultProfile = editable.agentDefaultProfile
            }

            var sessionDefaultVisible: [String: Bool]?
            do {
                let sessionJson = try loaded.session.get()
                let session = try JSONDecoder().decode(SessionState.self, from: Data(sessionJson.utf8))
                self.recent = session.recent
                sessionDefaultVisible = session.default_visible
            } catch {
                self.sessionLoadDegraded = true
                self.recent = []
                self.recordDiagnostic("Hortus startup: session fallback to empty state (\(error))")
            }

            do {
                if let json = try loaded.layout.get() {
                    let saved = try JSONDecoder().decode(LayoutState.self, from: Data(json.utf8))
                    self.initial.layout.restore(saved)
                    self.latestSize = self.initial.layout.size
                    self.defaultVisible = Dictionary(
                        uniqueKeysWithValues: self.initial.layout.visible.map { ($0.key.rawValue, $0.value) }
                    )
                }
            } catch {
                self.layoutLoadDegraded = true
                self.initial.layout.reset()
                self.latestSize = self.initial.layout.size
                self.defaultVisible = ["left": true, "right": true]
                self.recordDiagnostic("Hortus startup: layout fallback to default (\(error))")
            }

            if let saved = sessionDefaultVisible, !saved.isEmpty {
                self.defaultVisible = saved
            }
            // 读到的旧 layout 先在初始窗口里迁移，再把规范化结果作为新窗口模板。
            self.layoutTemplate = self.initial.layout.persistedState
            for region in Region.allCases {
                self.initial.layout.visible[region] = self.defaultVisible[region.rawValue] ?? true
            }
            self.configure(self.initial)
            self.coreBootstrapped = true
        }
        bootstrapTask = task
        await task.value
        bootstrapTask = nil
    }

    private func recoverAgentSessionsIfNeeded() async {
        guard !agentSessionsRecovered, let core else { return }
        agentSessionsRecovered = true
        recoveredSessions = Int((try? await Task.detached { try core.recoverAgentSessions() }.value) ?? 0)
    }

    func start(arguments args: [String] = ProcessInfo.processInfo.arguments, core providedCore: WorkspaceCore? = nil) async {
        guard !started, !isFolderSessionActive else {
            ready = true
            return
        }
        started = true
        isFolderSessionActive = true
        restoring = true
        defer {
            restoring = false
            ready = true
            if !sessionLoadDegraded {
                scheduleSessionSave(userInitiated: false)
            }
        }
        await bootstrapCoreIfNeeded(core: providedCore)
        guard let core else { return }
        await recoverAgentSessionsIfNeeded()
        inspectionLaunch = !Self.shouldPersistSession(
            arguments: args,
            cacheOverride: ProcessInfo.processInfo.environment["HORTUS_CACHE_DIR"] != nil
        )
        if let arg = args.first(where: { $0.hasPrefix("--vault=") }) {
            _ = await openNow(String(arg.dropFirst("--vault=".count)), source: initial.workspace)
        } else if !args.contains("--empty") {
            let restoredSession: SessionState?
            do {
                let sessionJson = try await Task.detached { try core.sessionJson() }.value
                restoredSession = try JSONDecoder().decode(SessionState.self, from: Data(sessionJson.utf8))
            } catch {
                sessionLoadDegraded = true
                recordDiagnostic("Hortus startup: session restore skipped due to unreadable session (\(error))")
                restoredSession = nil
            }
            if let session = restoredSession {
                let windows = session.windows ?? session.last_vault.map { path in
                    let old = session.recent.first { $0.path == path }
                    return [WindowState(id: UUID().uuidString, path: path, tabs: old?.tabs ?? [],
                                        selected: old?.selected, views: old?.views ?? [:], frame: nil)]
                } ?? []
                // An open window can be restored even after its recent entry was cleared.
                recentSuppressedRoots.formUnion(Set(windows.map(\.path)).subtracting(session.recent.map(\.path)))
                for (index, window) in windows.enumerated() {
                    _ = await openNow(window.path, source: index == 0 ? initial.workspace : nil, restoring: window)
                }
            }
        }
    }

    func configure(_ record: WindowRecord) {
        guard let core else { return }
        record.lastVisible = visibility(record)
        record.workspace.configure(application: self, core: core, layout: record.layout)
        record.layout.onSizeChange = { [weak self, weak record] in
            guard let self, let record, !self.restoring else { return }
            self.latestSize = record.layout.size
        }
        record.layout.onChange = { [weak self, weak record] in
            guard let self, let record else { return }
            self.layoutChanged(record.workspace)
        }
    }

    /// 新窗口从最新模板开始；恢复窗口优先自己的布局，旧会话使用迁移后的模板。
    func makeLayout(saved: LayoutState? = nil) -> Layout {
        let layout = Layout(userDefaults: userDefaults)
        if let saved {
            layout.restore(saved)
        } else {
            if let layoutTemplate { layout.restore(layoutTemplate, copyingTemplate: true) }
            layout.size = latestSize
            for region in Region.allCases {
                layout.visible[region] = defaultVisible[region.rawValue] ?? true
            }
        }
        return layout
    }

    /// 显式检查启动不能覆盖真实会话；隔离缓存内仍允许检查保存与恢复。
    static func shouldPersistSession(arguments: [String], cacheOverride: Bool) -> Bool {
        cacheOverride || !arguments.contains { $0 == "--empty" || $0.hasPrefix("--vault=") }
    }

    /// 所有打开请求串行化，规范化路径在创建句柄前去重，返回 root 后再确认。
    func openFolder(_ path: String, source: Workspace? = nil) async {
        _ = await openFolderReturningRecord(path, source: source)
    }

    @discardableResult
    func openFolderReturningRecord(_ path: String, source: Workspace? = nil) async -> WindowRecord? {
        let previous = opening
        var opened: WindowRecord?
        let task = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            opened = await self.openFolderInOpenQueue(path, source: source)
        }
        opening = task
        await task.value
        return opened
    }

    /// 供已处于 `opening` 串行队列中的 `OpenRouter` 调用，避免嵌套 await `opening` 死锁。
    @discardableResult
    func openFolderInOpenQueue(_ path: String, source: Workspace? = nil) async -> WindowRecord? {
        await bootstrapCoreIfNeeded()
        // 打开或激活另一窗口前完成原窗口的失焦保存，正文仍由原窗口持有。
        await source?.saveAllDocuments()
        return await openNow(path, source: source)
    }

    /// 统一路由入口：Finder、命令行、「打开文件…」与冲突副本全部串行经由 `OpenRouter`。
    @discardableResult
    func openExternalURLs(_ urls: [URL], presentAlerts: Bool = true) async -> [OpenRouteOutcome] {
        let previous = opening
        var outcomes: [OpenRouteOutcome] = []
        let task = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            outcomes = await OpenRouter.route(urls: urls, in: self, presentAlerts: presentAlerts)
        }
        opening = task
        await task.value
        return outcomes
    }

    @discardableResult
    func openExternalPath(_ path: String, presentAlerts: Bool = true) async -> OpenRouteOutcome {
        let outcomes = await openExternalURLs([URL(fileURLWithPath: path)], presentAlerts: presentAlerts)
        return outcomes.first ?? .failed(path: path, message: L10n.string("Operation failed"))
    }

    func chooseFiles() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.prompt = L10n.string("Open file")
        panel.delegate = openFilePanelDelegate
        panel.begin { [weak self] response in
            guard response == .OK, !panel.urls.isEmpty else { return }
            let urls = panel.urls
            Task { await self?.openExternalURLs(urls) }
        }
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

    func presentOpenFailures(_ failures: [(path: String, message: String)]) {
        guard !failures.isEmpty else { return }
        if let presentOpenAlert {
            presentOpenAlert(failures)
            return
        }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = L10n.string("Unable to Open File")
        if failures.count == 1, let only = failures.first {
            let name = StandalonePathFormatting.displayFileName(for: only.path)
            alert.informativeText = "\(name)\n\(only.message)"
        } else {
            alert.informativeText = failures.prefix(5).map { failure in
                let name = StandalonePathFormatting.displayFileName(for: failure.path)
                return "• \(name): \(failure.message)"
            }.joined(separator: "\n")
        }
        alert.addButton(withTitle: L10n.string("OK"))
        alert.runModal()
    }

    private func openNow(_ path: String, source: Workspace?, restoring state: WindowState? = nil) async -> WindowRecord? {
        guard let core else { return nil }
        do {
            let canonical = try await Task.detached {
                let url = URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL
                guard try url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else {
                    throw CocoaError(.fileReadInvalidFileName)
                }
                return url.path
            }.value
            if state == nil, let record = mostRecentWindow(root: canonical) {
                reopenFolder(record, root: canonical)
                return record
            }
            let context: VaultContext
            if let old = contexts[canonical] { context = old }
            else {
                let handle = try await Task.detached { try core.openVault(path: canonical) }.value
                let root = handle.root()
                if let old = contexts[root] {
                    await Task.detached { handle.close() }.value
                    context = old
                } else {
                    context = VaultContext(handle: handle)
                    contexts[root] = context
                }
            }
            if state == nil, let existing = mostRecentWindow(root: context.root) {
                reopenFolder(existing, root: context.root)
                return existing
            }
            isFolderSessionActive = true
            await recoverAgentSessionsIfNeeded()
            let record: WindowRecord
            let reused: Bool
            if let source, source.root == nil, let empty = records.first(where: { $0.workspace === source }) {
                record = empty
                reused = true
            } else if source == nil, state == nil, initial.workspace.root == nil {
                record = initial
                reused = true
            } else {
                record = WindowRecord(
                    id: state?.id ?? UUID().uuidString,
                    layout: makeLayout(saved: state?.layout),
                    userDefaults: userDefaults
                )
                configure(record)
                records.append(record)
                reused = false
            }
            record.restoredFrame = state?.frame
            if let state {
                if record.id == bootstrapID { bootstrapID = state.id }
                record.id = state.id
                // 复用空窗口时套用会话布局；新记录的布局已在 makeLayout 里。
                if reused, let savedLayout = state.layout { record.layout.restore(savedLayout) }
            }
            let old = recent.first { $0.path == context.root }
            let saved = state.map { VaultState(path: context.root, tabs: $0.tabs, selected: $0.selected,
                                               views: $0.views, visible: $0.visible ?? old?.visible) } ?? old
            if let visible = saved?.visible {
                for region in Region.allCases {
                    record.layout.visible[region] = visible[region.rawValue]
                        ?? defaultVisible[region.rawValue] ?? true
                }
            }
            record.lastVisible = visibility(record)
            await record.workspace.attach(context, state: saved)
            if state == nil { recentSuppressedRoots.remove(context.root) }
            if record.window == nil {
                // 首个 Scene 已由 SwiftUI 创建时不再重复打开；纯轻量冷启动后再开文件夹则主动拉起 main 窗口。
                if record !== initial {
                    showWindow?(record.id)
                } else if !mainWindowPresented {
                    mainWindowPresented = true
                    showMainWindow?()
                }
            } else {
                restoreFrame(record)
                activate(record)
            }
            remember(record)
            scheduleSessionSave()
            return record
        } catch {
            // 每个失败库有自己的可见错误，后续有效窗口仍可恢复。
            if !isFolderSessionActive && source == nil && state == nil {
                presentOpenFailures([(path, L10n.error(error))])
                return nil
            }
            let target = source.flatMap { source in records.first { $0.workspace === source } } ?? {
                let record = WindowRecord(layout: makeLayout(), userDefaults: userDefaults)
                configure(record); records.append(record); showWindow?(record.id)
                return record
            }()
            target.workspace.error = "\(path): \(L10n.error(error))"
            return nil
        }
    }

    private func reopenFolder(_ record: WindowRecord, root: String) {
        recentSuppressedRoots.remove(root)
        activate(record)
        scheduleSessionSave()
    }

    func register(_ window: NSWindow, record: WindowRecord) {
        guard record.window !== window else { return }
        InspectionWindowPolicy.prepareWindow(window)
        record.window = window
        let delegate = VaultWindowDelegate(application: self, record: record, forwarding: window.delegate)
        record.delegate = delegate
        window.delegate = delegate
        window.titlebarAppearsTransparent = false
        window.titlebarSeparatorStyle = .none
        syncToolbarDisplayMode(for: window)
        DispatchQueue.main.async { [weak self, weak window] in
            guard let self, let window else { return }
            self.syncToolbarDisplayMode(for: window)
        }
        restoreFrame(record)
        if activeID == record.id { activate(record) }
        if record.focusGuard == nil { record.focusGuard = ToolbarFocusGuard(window: window) }
        syncKeyWindow()
    }

    private func restoreFrame(_ record: WindowRecord) {
        guard let window = record.window else { return }
        if let frame = record.restoredFrame {
            window.setFrame(frame.restored(in: NSScreen.screens.map(\.visibleFrame), cascade: records.firstIndex(where: { $0 === record }) ?? 0), display: true)
            record.restoredFrame = nil
        } else if records.count > 1 {
            window.cascadeTopLeft(from: NSPoint(x: 48 + records.count * 24, y: Int(NSScreen.main?.visibleFrame.maxY ?? 900) - records.count * 24))
        }
    }

    func registerStandaloneController(_ controller: StandaloneDocumentController) {
        standaloneRecords.append(controller)
        keyStandaloneID = controller.id
        showStandaloneWindow?(controller.id)
    }

    func registerStandalone(_ window: NSWindow, controller: StandaloneDocumentController) {
        guard controller.window !== window else { return }
        InspectionWindowPolicy.prepareWindow(window)
        controller.window = window
        let delegate = StandaloneWindowDelegate(application: self, controller: controller, forwarding: window.delegate)
        controller.delegate = delegate
        window.delegate = delegate
        window.minSize = NSSize(
            width: StandaloneToolbarLayout.minimumWindowWidth,
            height: StandaloneToolbarLayout.minimumWindowHeight
        )
        window.titlebarAppearsTransparent = false
        window.titlebarSeparatorStyle = .none
        syncToolbarDisplayMode(for: window)
        DispatchQueue.main.async { [weak self, weak window] in
            guard let self, let window else { return }
            self.syncToolbarDisplayMode(for: window)
        }
        controller.syncWindowProperties()
        if standaloneRecords.count > 1 {
            let offset = standaloneRecords.count * 24
            window.cascadeTopLeft(from: NSPoint(x: 72 + offset, y: Int(NSScreen.main?.visibleFrame.maxY ?? 900) - 40 - offset))
        }
        if controller.focusGuard == nil {
            controller.focusGuard = ToolbarFocusGuard(window: window)
        }
        if keyStandaloneID == controller.id {
            activateStandalone(controller)
        }
        syncKeyWindow()
        controller.focusEditor()
    }

    func activateStandalone(_ controller: StandaloneDocumentController) {
        becameActiveStandalone(controller)
        InspectionWindowPolicy.present(controller.window)
        syncKeyWindow()
    }

    func becameActiveStandalone(_ controller: StandaloneDocumentController) {
        keyStandaloneID = controller.id
        syncKeyWindow()
        controller.syncFocusDiagramMenu()
    }

    func activate(_ record: WindowRecord) {
        becameActive(record)
        InspectionWindowPolicy.present(record.window)
        syncKeyWindow()
    }

    func syncKeyWindow() {
        let keyWindow = NSApp?.keyWindow
        let hasKeyWindow = keyWindow != nil
        if self.hasKeyWindow != hasKeyWindow { self.hasKeyWindow = hasKeyWindow }
        if let keyWindow {
            if let standalone = standaloneRecords.first(where: { $0.window === keyWindow }) {
                if keyStandaloneID != standalone.id { keyStandaloneID = standalone.id }
            } else if records.contains(where: { $0.window === keyWindow }) {
                if keyStandaloneID != nil { keyStandaloneID = nil }
            }
        }
        if let currentStandaloneID = keyStandaloneID,
           !standaloneRecords.contains(where: { $0.id == currentStandaloneID && !$0.closing }) {
            keyStandaloneID = nil
        }
    }

    /// 保存成功后只广播设置值；运行中的 shell/Agent 进程与会话保持原样。
    func applySettings(fontSize: Double, defaultView: String, bodyFont: String?, codeFont: String?, terminalFont: String?) {
        self.fontSize = fontSize
        self.defaultView = defaultView
        self.bodyFont = bodyFont
        self.codeFont = codeFont
        self.terminalFont = terminalFont
        for record in records where !record.closing {
            record.workspace.applySettings(
                fontSize: fontSize,
                defaultView: defaultView,
                bodyFont: bodyFont,
                codeFont: codeFont,
                terminalFont: terminalFont
            )
        }
        for standalone in standaloneRecords where !standalone.closing {
            standalone.applySettings(fontSize: fontSize, bodyFont: bodyFont, codeFont: codeFont)
        }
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

    func applyAgentProfiles(_ profiles: [StructuredAgentProfileInfo], defaultProfile: String?) {
        self.agentProfiles = profiles
        self.agentDefaultProfile = defaultProfile
        for record in records where !record.closing {
            record.workspace.agentPanel.syncProfiles(profiles, defaultProfile: defaultProfile)
        }
    }

    func applyShowToolbarLabels(_ enabled: Bool) {
        showToolbarLabels = enabled
        userDefaults.set(enabled, forKey: Self.showToolbarLabelsDefaultsKey)
        syncAllWindowToolbars()
    }

    func applyShowFormatToolbar(_ enabled: Bool) {
        showFormatToolbar = enabled
        userDefaults.set(enabled, forKey: Self.showFormatToolbarDefaultsKey)
    }

    func syncAllWindowToolbars() {
        for record in records where !record.closing {
            if let window = record.window {
                syncToolbarDisplayMode(for: window)
            }
        }
        for standalone in standaloneRecords where !standalone.closing {
            if let window = standalone.window {
                syncToolbarDisplayMode(for: window)
            }
        }
    }

    func syncToolbarDisplayMode(for window: NSWindow) {
        guard let toolbar = window.toolbar else { return }
        let desired: NSToolbar.DisplayMode = showToolbarLabels ? .iconAndLabel : .iconOnly
        if toolbar.displayMode != desired {
            toolbar.displayMode = desired
        }
        let isReading: Bool? = {
            if let record = records.first(where: { $0.window === window }) {
                return record.workspace.current?.document?.reading
            }
            if let standalone = standaloneRecords.first(where: { $0.window === window }) {
                return standalone.document.reading
            }
            return nil
        }()
        Self.syncToolbarItemLabels(in: toolbar, isReading: isReading)
    }

    static func syncToolbarItemLabels(in toolbar: NSToolbar, isReading: Bool? = nil) {
        var labels: [String: String] = [
            "left-panel": L10n.string("Left Sidebar"),
            "left-tools": L10n.string("Tools"),
            "left-add": L10n.string("Add"),
            "editor-alignment": "",
            "editor-tabs": "",
            "source-mode": L10n.string("Source"),
            "right-add": L10n.string("Add"),
            "right-tools": L10n.string("Tools"),
            "right-panel": L10n.string("Right Sidebar"),
            "standalone-open-folder": L10n.string("Open Containing Folder"),
            "standalone-source-mode": L10n.string("Source"),
            "standalone-toggle-outline": L10n.string("Outline"),
        ]
        if let isReading {
            let toggleLabel = isReading ? L10n.string("Editing") : L10n.string("Reading")
            labels["read-edit-toggle"] = toggleLabel
            labels["standalone-toggle-view"] = toggleLabel
        }
        for item in toolbar.items {
            let id = item.itemIdentifier.rawValue
            if let localized = labels[id], item.label != localized {
                item.label = localized
            }
        }
    }

    func openSettings(tab: SettingsModel.Tab) {
        preferredSettingsTab = tab
        openSettingsHandler?()
    }

    func becameActive(_ record: WindowRecord) {
        keyStandaloneID = nil
        activeID = record.id
        activation += 1; record.lastUsed = activation
        remember(record, promote: true)
    }

    private func mostRecentWindow(root: String) -> WindowRecord? {
        records.filter { !$0.closing && $0.workspace.root == root }.max { $0.lastUsed < $1.lastUsed }
    }

    /// 占位加载标签也预留唯一性；不能在异步打开完成前再创建一份会话。
    func owner(of path: String, from workspace: Workspace) -> WindowRecord? {
        guard let root = workspace.root else { return nil }
        return records.first { $0.workspace.root == root && $0.workspace.tabs.contains { $0.path == path } }
    }


    /// 受移到废纸篓影响的打开标签：单文件精确匹配，文件夹含全部子笔记。
    func tabsUnder(root: String, path: String, directory: Bool) -> [(WindowRecord, String)] {
        let prefix = directory ? path + "/" : nil
        var result: [(WindowRecord, String)] = []
        for record in records where record.workspace.root == root {
            for tab in record.workspace.tabs {
                let inside = tab.path == path || (prefix.map({ tab.path.hasPrefix($0) }) == true)
                if inside { result.append((record, tab.path)) }
            }
        }
        return result
    }

    /// 重命名成功后的同库全局迁移：全部窗口的标签、选中、视图记录与文档会话
    /// 一次性搬到新路径，文件树与搜索索引立即同步，不等文件监听批次。
    @discardableResult
    func entryRenamed(root: String, oldPath: String, entry: TreeEntry) -> [Task<Void, Never>] {
        var relocations: [Task<Void, Never>] = []
        for record in records where record.workspace.root == root {
            relocations += record.workspace.applyRename(oldPath: oldPath, entry: entry)
        }
        contexts[root]?.entryRenamed(oldPath: oldPath, entry: entry)
        if let core {
            let newPath = entry.path
            let directory = entry.directory
            relocations.append(Task.detached {
                try? core.renameDiagramState(vault: root, oldPath: oldPath, newPath: newPath,
                                             directory: directory)
            })
        }
        return relocations
    }
    private func recordDiagnostic(_ message: String) {
        restorationDiagnostics.append(message)
        fputs(message + "\n", stderr)
    }

    func recordDuplicate(_ path: String, window: Workspace) {
        let message = "Hortus session: duplicate note skipped in window \(records.first { $0.workspace === window }?.id ?? "?"): \(path)"
        recordDiagnostic(message)
    }

    private func visibility(_ record: WindowRecord) -> [String: Bool] {
        Dictionary(uniqueKeysWithValues: record.layout.visible.map { ($0.key.rawValue, $0.value) })
    }

    func layoutChanged(_ workspace: Workspace) {
        guard let record = records.first(where: { $0.workspace === workspace }) else { return }
        let visible = visibility(record)
        let changed = visible != record.lastVisible
        record.lastVisible = visible
        guard !restoring else { return }
        // 最近改动的窗口成为新窗口的默认模板；尺寸仍取应用最新的窗口尺寸。
        var template = record.layout.persistedState
        for region in Region.allCases {
            template.regions[region.rawValue]?.size = Double(
                latestSize[region] ?? record.layout.size[region] ?? Layout.defaultSidebarWidth
            )
        }
        layoutTemplate = template
        remember(record, visibleWrite: changed)
        guard isFolderSessionActive else { return }
        layoutDirty = true
        scheduleLayoutSave()
        scheduleSessionSave()
    }

    func clearRecent() {
        recentSuppressedRoots.formUnion(records.compactMap { $0.workspace.root })
        recent.removeAll()
        guard !inspectionLaunch, let core else { return }
        // Enqueue before returning so an immediate save or shutdown runs after the clear.
        saves.async { [weak self] in
            do {
                try core.clearRecent()
            } catch {
                Task { @MainActor [weak self] in
                    self?.terminationHost.error = L10n.error(error)
                }
            }
        }
    }

    var finderRevealURL: URL? {
        if let standalone = activeStandalone {
            return URL(fileURLWithPath: standalone.canonicalPath)
        }
        let workspace = active?.workspace ?? initial.workspace
        guard let root = workspace.root else { return nil }
        let folder = URL(fileURLWithPath: root, isDirectory: true)
        return workspace.selected.map { folder.appendingPathComponent($0) } ?? folder
    }

    func revealInFinder() {
        if let url = finderRevealURL { revealInFinderHandler(url) }
    }

    private func remember(_ record: WindowRecord, visibleWrite: Bool = false, promote: Bool = false) {
        guard let root = record.workspace.root, !recentSuppressedRoots.contains(root) else { return }
        let previous = recent.first { $0.path == root }
        let state = VaultState(path: root, tabs: record.workspace.tabs.map(\.path), selected: record.workspace.selected,
                               views: record.workspace.sessionViews(), visible: visibleWrite ? visibility(record) : previous?.visible ?? visibility(record))
        if let index = recent.firstIndex(where: { $0.path == root }) {
            recent.remove(at: index)
            recent.insert(state, at: promote ? 0 : index)
        } else { recent.insert(state, at: 0) }
        recent = Array(recent.prefix(20))
    }

    func snapshot() -> SessionState {
        for record in records { remember(record) }
        let windows = records.compactMap { record -> WindowState? in
            guard let root = record.workspace.root else { return nil }
            return WindowState(id: record.id, path: root, tabs: record.workspace.tabs.map(\.path),
                               selected: record.workspace.selected, views: record.workspace.sessionViews(),
                               frame: record.window.map { WindowFrame(window: $0) }, visible: visibility(record),
                               layout: record.layout.state)
        }
        return SessionState(last_vault: active?.workspace.root ?? recent.first?.path, recent: recent,
                            windows: windows, default_visible: defaultVisible)
    }

    /// 会话写入的唯一防抖入口（250ms）。布局变更经 layoutChanged 触发；
    /// Workspace 只在标签、选中项或阅读/编辑视图变化时单独触发，不在布局操作后重复调用。
    func scheduleSessionSave(userInitiated: Bool = true) {
        guard !restoring, !inspectionLaunch, isFolderSessionActive else { return }
        if userInitiated {
            sessionDirty = true
            sessionLoadDegraded = false
        } else if sessionLoadDegraded && !sessionDirty {
            return
        }
        sessionTask?.cancel()
        sessionTask = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
            await self?.persistSession()
        }
    }

    func persistSession() async {
        guard !inspectionLaunch, isFolderSessionActive, let core else { return }
        do {
            let json = String(decoding: try JSONEncoder().encode(snapshot()), as: UTF8.self)
            try await save { try core.saveWindowSession(json: json) }
        } catch { active?.workspace.error = L10n.error(error) }
    }

    func scheduleLayoutSave() {
        guard !restoring, isFolderSessionActive else { return }
        layoutTask?.cancel()
        layoutTask = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
            guard let self, self.isFolderSessionActive, let core = self.core, let state = self.layoutTemplate else { return }
            do {
                let json = String(decoding: try JSONEncoder().encode(state), as: UTF8.self)
                try await self.save { try core.saveLayout(json: json) }
                self.layoutDirty = false
            } catch { self.active?.workspace.error = L10n.error(error) }
        }
    }

    private func save<T: Sendable>(_ operation: @escaping @Sendable () throws -> T) async throws -> T {
        try await withCheckedThrowingContinuation { continuation in
            saves.async { continuation.resume(with: Result(catching: operation)) }
        }
    }

    func requestClose(_ record: WindowRecord) {
        guard !record.closing else { return }
        if records.count == 1 && standaloneRecords.isEmpty { NSApp.terminate(nil); return }
        record.closing = true
        guard confirmActiveTasks(record.workspace.activeTasks, action: .close, host: record.workspace) else {
            record.closing = false
            return
        }
        cancelTabDrags(in: record.workspace)
        Task {
            guard await record.workspace.prepareDocumentsForClose() == .ready else { record.closing = false; return }
            remember(record)
            await detach(record.workspace)
            record.window?.delegate = record.delegate?.forwarding
            // close() 可以同步触发 AppKit 的最后一个窗口退出判定。
            if record === initial { mainWindowPresented = false }
            record.window?.close()
            record.delegate = nil; record.focusGuard = nil
            if records.count == 1 {
                // 仍有轻量窗存活时保留初始占位记录，避免 `initial` 越界。
                record.window = nil
                record.closing = false
                if let standalone = standaloneRecords.first {
                    activateStandalone(standalone)
                }
            } else {
                records.removeAll { $0 === record }
                activeID = records.first?.id
            }
            await persistSession()
        }
    }

    func requestCloseStandalone(_ controller: StandaloneDocumentController, terminateIfLast: Bool = true) {
        guard !controller.closing else { return }
        if terminateIfLast, standaloneRecords.count == 1, !hasLiveFolderWindow, NSApp?.isRunning == true {
            NSApp.terminate(nil)
            return
        }
        controller.closing = true
        Task {
            guard await controller.prepareDocumentForClose() == .ready else {
                controller.closing = false
                return
            }
            await finalizeStandaloneClose(controller)
        }
    }

    /// 升格至文件夹标签后的轻量窗清理：文档已由升格闸门完成持久化，直接停止监听并安全关窗。
    func closeStandaloneAfterPromotion(_ controller: StandaloneDocumentController) async {
        controller.closing = true
        await finalizeStandaloneClose(controller)
    }

    private func finalizeStandaloneClose(_ controller: StandaloneDocumentController) async {
        controller.focusSession = nil
        controller.document.stopForShutdown()
        await controller.stopWatchingAndWait()
        standaloneRecords.removeAll { $0 === controller }
        controller.window?.delegate = controller.delegate?.forwarding
        controller.window?.close()
        controller.delegate = nil
        controller.focusGuard = nil
        controller.window = nil
        if keyStandaloneID == controller.id {
            keyStandaloneID = standaloneRecords.first?.id
        }
        syncKeyWindow()
    }

    func detach(_ workspace: Workspace) async {
        if let record = records.first(where: { $0.workspace === workspace }) { remember(record) }
        let context = workspace.context
        await workspace.releaseDocuments()
        if let context, context.windowCount == 0 {
            contexts.removeValue(forKey: context.root)
            await context.close()
        }
        scheduleSessionSave()
    }

    /// 嵌套退出循环只依赖 DispatchGroup 与 RunLoop 源，不依赖 MainActor Task。
    func prepareShutdown(completion: @escaping @Sendable ([String]) -> Void) {
        let group = DispatchGroup()
        let collector = ShutdownFailures()
        for record in records {
            group.enter()
            let root = record.workspace.root ?? record.id
            record.workspace.prepareShutdown { paths in
                collector.append(paths.map { root + "/" + $0 }); group.leave()
            }
        }
        for standalone in standaloneRecords {
            group.enter()
            standalone.prepareShutdown { paths in
                collector.append(paths); group.leave()
            }
        }
        Self.finishDocuments(group: group, collector: collector, completion: completion)
    }

    nonisolated private static func finishDocuments(group: DispatchGroup, collector: ShutdownFailures,
                                                    completion: @escaping @Sendable ([String]) -> Void) {
        group.notify(queue: .global(qos: .userInitiated)) { completion(collector.values) }
    }

    func beginShutdownCleanup(completion: @escaping @Sendable () -> Void) {
        sessionTask?.cancel(); layoutTask?.cancel()
        tabDrags = [:]
        let core = core
        let shouldPersistSession = isFolderSessionActive && !inspectionLaunch && (!sessionLoadDegraded || sessionDirty)
        let session = shouldPersistSession ? (try? JSONEncoder().encode(snapshot())) : nil
        let layout = (isFolderSessionActive && layoutDirty)
            ? (try? JSONEncoder().encode(layoutTemplate ?? initial.layout.persistedState))
            : nil
        let group = DispatchGroup()
        for record in records { group.enter(); record.workspace.beginShutdownCleanup { group.leave() } }
        for standalone in standaloneRecords { group.enter(); standalone.beginShutdownCleanup { group.leave() } }
        for context in contexts.values { group.enter(); context.close { group.leave() } }
        let delay = records.map { $0.workspace.shutdownDelayForInspection }.max() ?? 0
        Self.finishCleanup(group: group, queue: saves, core: core, session: session, layout: layout,
                           delay: delay, completion: completion)
    }

    nonisolated private static func finishCleanup(group: DispatchGroup, queue: DispatchQueue, core: WorkspaceCore?,
                                                 session: Data?, layout: Data?, delay: Double,
                                                 completion: @escaping @Sendable () -> Void) {
        queue.async {
            group.wait()
            do {
                if let core, let layout { try core.saveLayout(json: String(decoding: layout, as: UTF8.self)) }
                if let core, let session { try core.saveWindowSession(json: String(decoding: session, as: UTF8.self)) }
            } catch { fputs("Hortus session save failed: \(error)\n", stderr) }
            if delay > 0 { Thread.sleep(forTimeInterval: delay) }
            completion()
        }
    }
}

private final class ShutdownFailures: @unchecked Sendable {
    private let lock = NSLock()
    private var paths: [String] = []
    func append(_ paths: [String]) { lock.lock(); self.paths += paths; lock.unlock() }
    var values: [String] { lock.lock(); defer { lock.unlock() }; return paths }
}

@MainActor
final class VaultWindowDelegate: NSObject, NSWindowDelegate {
    weak var application: ApplicationWorkspace?
    weak var record: WindowRecord?
    nonisolated(unsafe) weak var forwarding: (any NSWindowDelegate)?
    init(application: ApplicationWorkspace, record: WindowRecord, forwarding: (any NSWindowDelegate)?) {
        self.application = application; self.record = record; self.forwarding = forwarding
    }
    override func responds(to selector: Selector!) -> Bool {
        if super.responds(to: selector) { return true }
        return MainActor.assumeIsolated { forwarding?.responds(to: selector) ?? false }
    }
    override func forwardingTarget(for selector: Selector!) -> Any? {
        forwarding
    }
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if let record { application?.requestClose(record) }
        return false
    }
    func windowDidBecomeKey(_ notification: Notification) {
        if let record { application?.becameActive(record) }
        forwarding?.windowDidBecomeKey?(notification)
    }
    func windowDidMove(_ notification: Notification) { application?.scheduleSessionSave(); forwarding?.windowDidMove?(notification) }
    func windowDidResize(_ notification: Notification) { application?.scheduleSessionSave(); forwarding?.windowDidResize?(notification) }
}

struct WindowRegistration: NSViewRepresentable {
    let application: ApplicationWorkspace
    let record: WindowRecord
    func makeNSView(context: Context) -> Probe { Probe(application: application, record: record) }
    func updateNSView(_ view: Probe, context: Context) { view.register() }
    final class Probe: NSView {
        weak var application: ApplicationWorkspace?
        weak var record: WindowRecord?
        init(application: ApplicationWorkspace, record: WindowRecord) {
            self.application = application; self.record = record; super.init(frame: .zero)
        }
        required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            InspectionWindowPolicy.prepareWindow(window)
            register()
        }
        func register() {
            guard let window, let record else { return }
            DispatchQueue.main.async { [weak self, weak window] in
                guard let self, let window else { return }
                self.application?.register(window, record: record)
            }
        }
    }
}
