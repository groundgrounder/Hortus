import AppKit
import SwiftUI
import HortusCore

@Observable @MainActor
final class WindowRecord: @MainActor Identifiable {
    var id: String {
        didSet { workspace.panePersistenceID = id }
    }
    let workspace: Workspace
    let layout: Layout
    weak var window: NSWindow?
    @ObservationIgnored var focusGuard: ToolbarFocusGuard?
    var closing = false
    /// 已通过保存检查并进入不可逆 `detach` 终态；退出与会话快照必须排除该窗口。
    var detaching = false
    var restoredFrame: WindowFrame?
    var lastUsed: UInt64 = 0
    var lastVisible: [String: Bool] = [:]

    init(id: String = UUID().uuidString, layout: Layout, userDefaults: UserDefaults = .standard) {
        self.id = id
        self.layout = layout
        workspace = Workspace(userDefaults: userDefaults)
        workspace.panePersistenceID = id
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
    private(set) var initial: WindowRecord
    var ready = false
    private(set) var recoveredSessions = 0
    nonisolated static let showToolbarLabelsDefaultsKey = "HortusShowToolbarLabels"
    nonisolated static let showFormatToolbarDefaultsKey = "HortusShowFormatToolbar"
    nonisolated static let apiModelsByProfileDefaultsKey = "HortusAgentApiModelsByProfile"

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
    var apiAgentProfiles: [ApiAgentProfileInfo] = []
    var apiModelsByProfile: [String: [String]] = [:]
    @ObservationIgnored let agentApiSecrets: any AgentApiSecretStore
    var agentDefaultProfile: String?
    var externalEditor: ExternalEditorConfigInfo = ExternalEditorConfigInfo(
        preset: nil,
        command: nil,
        args: [],
        configured: false
    )
    var externalEditorConfigured: Bool { externalEditor.configured }
    @ObservationIgnored let sourceNavigation = SourceNavigationDispatcher()
    var preferredSettingsTab: SettingsModel.Tab?
    @ObservationIgnored var revealInFinderHandler: (URL) -> Void = {
        NSWorkspace.shared.activateFileViewerSelecting([$0])
    }
    @ObservationIgnored var openSettingsHandler: (() -> Void)?
    var defaultVisible: [String: Bool] = ["left": true, "right": true]
    var latestSize: [Region: CGFloat] = [.left: Layout.defaultSidebarWidth, .right: Layout.defaultSidebarWidth]
    @ObservationIgnored var core: WorkspaceCore?
    @ObservationIgnored private(set) var vaultWindowControllers: [String: VaultWindowController] = [:]
    /// 仅由应用入口启用，纯模型调用不触发图形界面。
    @ObservationIgnored var presentsVaultWindows = false
    @ObservationIgnored private(set) var standaloneWindowControllers: [String: StandaloneWindowController] = [:]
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
    @ObservationIgnored private var closingWindowTasks: [String: Task<Void, Never>] = [:]
    @ObservationIgnored private(set) var persistsSession = true
    @ObservationIgnored private var inspectionLaunch = false
    @ObservationIgnored private let openFilePanelDelegate = OpenFilePanelDelegate()
    @ObservationIgnored let userDefaults: UserDefaults

    init(userDefaults: UserDefaults = .standard,
         agentApiSecrets: any AgentApiSecretStore = FileAgentApiSecretStore.shared) {
        self.userDefaults = userDefaults
        self.agentApiSecrets = agentApiSecrets
        showToolbarLabels = userDefaults.bool(forKey: Self.showToolbarLabelsDefaultsKey)
        if userDefaults.object(forKey: Self.showFormatToolbarDefaultsKey) == nil {
            showFormatToolbar = true
        } else {
            showFormatToolbar = userDefaults.bool(forKey: Self.showFormatToolbarDefaultsKey)
        }
        apiModelsByProfile = Self.loadApiModelsByProfile(from: userDefaults)
        let record = WindowRecord(layout: Layout(userDefaults: userDefaults), userDefaults: userDefaults)
        initial = record
        records = [record]
        activeID = record.id
    }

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
        records.contains { !$0.closing && ($0.window != nil || $0.workspace.root != nil) }
    }
    var hasAnyOpenWindow: Bool {
        hasLiveFolderWindow || !standaloneRecords.isEmpty
    }
    /// 应用级未保存提示的唯一宿主：当前活跃窗口的库；提示本身不绑定具体窗口。
    var terminationHost: Workspace { active?.workspace ?? initial.workspace }
    var skipsActiveTaskPrompts: Bool { inspectionLaunch || inspectionInProgress }
    var isInspectionLaunch: Bool { inspectionLaunch }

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
        records.first { $0.id == (id ?? initial.id) }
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

            async let apiProfiles = Task.detached { try? service.apiAgentProfiles() }.value
            let loaded = await Task.detached {
                (
                    layout: Result<String?, Error> { try service.layoutJson() },
                    session: Result<String, Error> { try service.sessionJson() },
                    fontSize: Result<Double, Error> { try service.fontSize() },
                    defaultView: Result<String, Error> { try service.defaultView() },
                    bodyFont: Result<String?, Error> { try service.bodyFont() },
                    codeFont: Result<String?, Error> { try service.codeFont() },
                    terminalFont: Result<String?, Error> { try service.terminalFont() },
                    editable: try? service.editableConfigStructured(),
                    externalEditor: try? service.externalEditorConfig()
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
            self.apiAgentProfiles = await apiProfiles ?? []
            if let editable = loaded.editable {
                self.agentProfiles = editable.agentProfiles
                self.agentDefaultProfile = editable.agentDefaultProfile
            }
            if let externalEditor = loaded.externalEditor {
                self.externalEditor = externalEditor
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
        persistsSession = Self.shouldPersistSession(
            arguments: args,
            cacheOverride: ProcessInfo.processInfo.environment["HORTUS_CACHE_DIR"] != nil
        )
        inspectionLaunch = Self.isAutomatedInspectionLaunch(arguments: args)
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
        record.workspace.agentPanel.syncApiModelsCache(apiModelsByProfile)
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
        #if DEBUG
        // 只有配置和缓存同时隔离时，自检才能回写临时会话以验证恢复。
        if InspectionWindowPolicy.hasBackgroundInspectionArgument(arguments),
           !cacheOverride || ProcessInfo.processInfo.environment["HORTUS_CONFIG_DIR"] == nil { return false }
        #endif
        return cacheOverride || !arguments.contains { $0 == "--empty" || $0.hasPrefix("--vault=") }
    }

    /// 仅 `#if DEBUG` 自检参数或显式自动化测试宿主免除活跃任务确认；普通 `--vault=` / `--empty` 启动仍弹出确认框。
    static func isAutomatedInspectionLaunch(
        arguments: [String] = ProcessInfo.processInfo.arguments,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Bool {
        #if DEBUG
        if InspectionWindowPolicy.hasBackgroundInspectionArgument(arguments) { return true }
        if InspectionWindowPolicy.isTruthy(environment["HORTUS_TEST_BACKGROUND"]) { return true }
        return false
        #else
        return false
        #endif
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
                    id: state.map { self.record($0.id) == nil ? $0.id : UUID().uuidString } ?? UUID().uuidString,
                    layout: makeLayout(saved: state?.layout),
                    userDefaults: userDefaults
                )
                configure(record)
                records.append(record)
                reused = false
            }
            record.restoredFrame = state?.frame
            if let state {
                if record.id != state.id, record.window == nil,
                   !records.contains(where: { $0 !== record && $0.id == state.id }) {
                    if activeID == record.id { activeID = state.id }
                    record.id = state.id
                }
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
                if presentsVaultWindows { presentVault(record) }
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
                configure(record); records.append(record)
                if presentsVaultWindows { presentVault(record) }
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

    func vaultController(for record: WindowRecord) -> VaultWindowController {
        if let existing = vaultWindowControllers[record.id] {
            precondition(existing.record === record)
            return existing
        }
        let controller = VaultWindowController(application: self, record: record)
        vaultWindowControllers[record.id] = controller
        return controller
    }

    func presentVault(_ record: WindowRecord) {
        guard !record.closing, records.contains(where: { $0 === record }) else { return }
        _ = vaultController(for: record)
        activate(record)
    }

    func unregister(_ controller: VaultWindowController) {
        let record = controller.record
        guard vaultWindowControllers[record.id] === controller else { return }
        vaultWindowControllers.removeValue(forKey: record.id)
        record.window = nil
        record.focusGuard = nil
    }

    func restoreFrame(_ record: WindowRecord) {
        guard let window = record.window else { return }
        if let frame = record.restoredFrame {
            window.setFrame(frame.restored(in: NSScreen.screens.map(\.visibleFrame), cascade: records.firstIndex(where: { $0 === record }) ?? 0), display: true)
            record.restoredFrame = nil
        } else if records.count > 1 {
            window.cascadeTopLeft(from: NSPoint(x: 48 + records.count * 24, y: Int(NSScreen.main?.visibleFrame.maxY ?? 900) - records.count * 24))
        }
    }

    func registerStandaloneController(_ controller: StandaloneDocumentController) {
        guard standaloneWindowControllers[controller.id] == nil else { return }
        standaloneRecords.append(controller)
        keyStandaloneID = controller.id
        let windowController = StandaloneWindowController(application: self, documentController: controller)
        standaloneWindowControllers[controller.id] = windowController
        windowController.show()
    }

    func unregisterStandaloneWindowController(_ windowController: StandaloneWindowController) {
        let controller = windowController.documentController
        guard standaloneWindowControllers[controller.id] === windowController else { return }
        standaloneWindowControllers.removeValue(forKey: controller.id)
        controller.window = nil
        controller.focusGuard = nil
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

    private static func loadApiModelsByProfile(from defaults: UserDefaults) -> [String: [String]] {
        guard let data = defaults.data(forKey: apiModelsByProfileDefaultsKey),
              let decoded = try? JSONDecoder().decode([String: [String]].self, from: data) else {
            return [:]
        }
        var cleaned: [String: [String]] = [:]
        for (id, models) in decoded {
            let normalized = AgentApiSessionBridge.normalizedModels(models)
            if !normalized.isEmpty {
                cleaned[id] = normalized
            }
        }
        return cleaned
    }

    private func saveApiModelsByProfile() {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        if let data = try? encoder.encode(apiModelsByProfile) {
            userDefaults.set(data, forKey: Self.apiModelsByProfileDefaultsKey)
        }
    }

    func applyApiModels(_ models: [String], for profileID: String) {
        let trimmedID = profileID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedID.isEmpty else { return }
        let normalized = AgentApiSessionBridge.normalizedModels(models)
        guard !normalized.isEmpty else { return }
        if apiModelsByProfile[trimmedID] != normalized {
            apiModelsByProfile[trimmedID] = normalized
            saveApiModelsByProfile()
        }
        for record in records where !record.closing {
            record.workspace.agentPanel.applyApiModels(normalized, for: trimmedID)
        }
    }

    func removeApiModels(for profileID: String) {
        guard apiModelsByProfile.removeValue(forKey: profileID) != nil else { return }
        saveApiModelsByProfile()
        for record in records where !record.closing {
            record.workspace.agentPanel.syncApiModelsCache(apiModelsByProfile)
        }
    }

    func applyAgentProfiles(_ profiles: [StructuredAgentProfileInfo], apiProfiles: [ApiAgentProfileInfo]? = nil,
                            defaultProfile: String?) {
        self.agentProfiles = profiles
        if let apiProfiles {
            self.apiAgentProfiles = apiProfiles
            let validIDs = Set(apiProfiles.map(\.id))
            let pruned = apiModelsByProfile.filter { validIDs.contains($0.key) }
            if pruned.count != apiModelsByProfile.count {
                apiModelsByProfile = pruned
                saveApiModelsByProfile()
            }
        }
        self.agentDefaultProfile = defaultProfile
        for record in records where !record.closing {
            if apiProfiles != nil {
                record.workspace.agentPanel.syncApiModelsCache(apiModelsByProfile)
            }
            record.workspace.agentPanel.syncProfiles(profiles, apiProfiles: self.apiAgentProfiles, defaultProfile: defaultProfile)
        }
    }

    func applyExternalEditor(_ config: ExternalEditorConfigInfo) {
        self.externalEditor = config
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

    static func syncToolbarItemLabels(in toolbar: NSToolbar, isReading: Bool? = nil, compactLeft: Bool = false) {
        var labels: [String: String] = [
            "left-panel": compactLeft ? L10n.string("Sidebar") : L10n.string("Left Sidebar"),
            "left-tools": L10n.string("Tools"),
            "left-add": L10n.string("Add"),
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
        guard !restoring, persistsSession else { return }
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
        guard persistsSession, let core else { return }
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
        guard !record.detaching, !record.workspace.releasing else { return }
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
        let liveRecords = records.filter { !$0.detaching && !$0.workspace.releasing }
        for record in liveRecords { remember(record) }
        let windows = liveRecords.compactMap { record -> WindowState? in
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
        guard !restoring, persistsSession, isFolderSessionActive else { return }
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
        guard persistsSession, isFolderSessionActive, let core else { return }
        do {
            let json = String(decoding: try JSONEncoder().encode(snapshot()), as: UTF8.self)
            try await save { try core.saveWindowSession(json: json) }
        } catch { active?.workspace.error = L10n.error(error) }
    }

    func scheduleLayoutSave() {
        guard !restoring, persistsSession, isFolderSessionActive else { return }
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
        let recordID = record.id
        let task = Task { @MainActor [weak self] in
            defer { self?.closingWindowTasks.removeValue(forKey: recordID) }
            guard let self else { return }
            guard await record.workspace.prepareDocumentsForClose() == .ready else { record.closing = false; return }
            self.remember(record)
            record.detaching = true
            await self.detach(record.workspace)
            record.window?.close()
            if let controller = self.vaultWindowControllers[record.id] { self.unregister(controller) }
            if self.records.count == 1 {
                // 仍有轻量窗存活时保留初始占位记录，避免 `initial` 越界。
                record.window = nil
                record.detaching = false
                record.closing = false
                if let standalone = self.standaloneRecords.first {
                    self.activateStandalone(standalone)
                }
            } else {
                self.records.removeAll { $0 === record }
                if self.initial === record, let survivor = self.records.first { self.initial = survivor }
                if self.activeID == record.id { self.activeID = self.records.first?.id }
            }
            await self.persistSession()
        }
        closingWindowTasks[recordID] = task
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
        controller.detaching = true
        controller.focusSession = nil
        controller.document.stopForShutdown()
        await controller.stopWatchingAndWait()
        standaloneRecords.removeAll { $0 === controller }
        if let windowController = standaloneWindowControllers[controller.id] {
            windowController.window?.close()
            unregisterStandaloneWindowController(windowController)
        } else {
            controller.window?.close()
        }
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
    func prepareShutdown(
        exemptedRevisions: [ObjectIdentifier: UInt64] = [:],
        completion: @escaping @Sendable ([String]) -> Void
    ) {
        let group = DispatchGroup()
        let collector = ShutdownFailures()
        for record in records where !record.detaching && !record.workspace.releasing {
            group.enter()
            let root = record.workspace.root ?? record.id
            record.workspace.prepareShutdown(exemptedRevisions: exemptedRevisions) { paths in
                collector.append(paths.map { root + "/" + $0 }); group.leave()
            }
        }
        for standalone in standaloneRecords where !standalone.detaching {
            group.enter()
            standalone.prepareShutdown(exemptedRevisions: exemptedRevisions) { paths in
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
        closingWindowTasks.values.forEach { $0.cancel() }
        closingWindowTasks.removeAll()
        tabDrags = [:]
        let core = core
        let shouldPersistSession = isFolderSessionActive && persistsSession && (!sessionLoadDegraded || sessionDirty)
        let session = shouldPersistSession ? (try? JSONEncoder().encode(snapshot())) : nil
        let layout = (isFolderSessionActive && persistsSession && layoutDirty)
            ? (try? JSONEncoder().encode(layoutTemplate ?? initial.layout.persistedState))
            : nil
        let group = DispatchGroup()
        for record in records where !record.detaching && !record.workspace.releasing {
            group.enter()
            record.workspace.beginShutdownCleanup { group.leave() }
        }
        for standalone in standaloneRecords where !standalone.detaching {
            group.enter()
            standalone.beginShutdownCleanup { group.leave() }
        }
        for context in contexts.values { group.enter(); context.close { group.leave() } }
        #if DEBUG
        let delay = records.map { $0.workspace.shutdownDelayForInspection }.max() ?? 0
        #else
        let delay = 0.0
        #endif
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
            #if DEBUG
            if delay > 0 { Thread.sleep(forTimeInterval: delay) }
            #else
            _ = delay
            #endif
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
