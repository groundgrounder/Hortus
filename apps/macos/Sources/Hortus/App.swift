import SwiftUI
import Darwin
import ScreenCaptureKit
import CoreGraphics

/// 启动时 LaunchServices 投递的 AppleEvent 类型。Finder 打开文件时，AppKit
/// 会在 `applicationWillFinishLaunching` 期间保留这个事件，随后再调用
/// `application(_:open:)` 传入文件 URL。
enum LaunchEventKind: Equatable {
    case openApplication
    case openDocuments
    case other

    @MainActor
    static func current() -> LaunchEventKind {
        guard let event = NSAppleEventManager.shared().currentAppleEvent else { return .other }
        switch UInt32(event.eventID) {
        case UInt32(kAEOpenApplication): return .openApplication
        case UInt32(kAEOpenDocuments): return .openDocuments
        default: return .other
        }
    }
}

enum LaunchDisposition: Equatable {
    case openFolder
    case openDocuments
    case waitForOpenDocuments

    static func decide(
        event: LaunchEventKind,
        hasExplicitFolderTarget: Bool,
        hasCommandLineTargets: Bool,
        hasQueuedDocuments: Bool
    ) -> LaunchDisposition {
        if hasExplicitFolderTarget { return .openFolder }
        if hasCommandLineTargets || hasQueuedDocuments { return .openDocuments }
        if event == .openDocuments { return .waitForOpenDocuments }
        return .openFolder
    }
}

@MainActor
enum UndoCommandRouter {
    private static func target(in window: NSWindow?, forRedo: Bool) -> NSTextView? {
        guard let text = window?.firstResponder as? NSTextView,
              text.isEditable, !text.hasMarkedText() else { return nil }
        if let cellEditor = text as? TableCellEditorTextView {
            let localAvailable = forRedo ? cellEditor.localUndoManager.canRedo : cellEditor.localUndoManager.canUndo
            if localAvailable { return cellEditor }
            guard let host = cellEditor.hostTextView, host.isEditable, !host.hasMarkedText() else { return nil }
            return host
        }
        return text
    }

    static func canUndo(in window: NSWindow? = NSApp.keyWindow) -> Bool {
        target(in: window, forRedo: false)?.undoManager?.canUndo == true
    }

    static func canRedo(in window: NSWindow? = NSApp.keyWindow) -> Bool {
        target(in: window, forRedo: true)?.undoManager?.canRedo == true
    }

    static func undo(in window: NSWindow? = NSApp.keyWindow) {
        guard let manager = target(in: window, forRedo: false)?.undoManager, manager.canUndo else { return }
        manager.undo()
    }

    static func redo(in window: NSWindow? = NSApp.keyWindow) {
        guard let manager = target(in: window, forRedo: true)?.undoManager, manager.canRedo else { return }
        manager.redo()
    }
}

/// ⌘W 的唯一路由：有选中标签的工作区窗口关标签，其余可关闭窗口关窗口。
/// 主菜单命令和测试共用这一入口，避免按窗口类型重复判断。
@MainActor
enum CloseCommandRouter {
    enum Target {
        case tab(Workspace, String)
        case window(NSWindow)
        case none
    }

    static func target(for window: NSWindow?, in application: ApplicationWorkspace) -> Target {
        guard let window else { return .none }
        guard let record = application.records.first(where: { $0.window === window }) else {
            // 设置、关于、独立轻量单文件窗口只关自身，绝不回头动文件夹窗口的标签。
            return .window(window)
        }
        if let selected = record.workspace.selected,
           record.workspace.tabs.contains(where: { $0.path == selected }) {
            return .tab(record.workspace, selected)
        }
        return .window(window)
    }

    static func perform(window: NSWindow? = NSApp.keyWindow, in application: ApplicationWorkspace) {
        switch target(for: window, in: application) {
        case let .tab(workspace, path): workspace.closeTab(path)
        case let .window(window): window.performClose(nil)
        case .none: break
        }
    }
}

/// 菜单快捷键的单一来源：命令视图与快捷键契约测试都读取这里。
enum MenuShortcutSpec: Equatable {
    case findAndReplace
    case closeTab
    case closeWindow

    var key: KeyEquivalent {
        switch self {
        case .findAndReplace: return "h"
        case .closeTab: return "w"
        case .closeWindow: return "w"
        }
    }

    var modifiers: EventModifiers {
        switch self {
        case .findAndReplace: return [.shift, .command]
        case .closeTab: return .command
        case .closeWindow: return [.shift, .command]
        }
    }

    var shortcut: KeyboardShortcut { KeyboardShortcut(key, modifiers: modifiers) }
}

/// 「文件」菜单关闭项的唯一列表：顺序、文案键、快捷键与启用条件都在这里定义。
@MainActor
enum CloseMenuCommand: CaseIterable, Hashable {
    case tab
    case allTabs
    case window

    var titleKey: String {
        switch self {
        case .tab: return "Close Tab"
        case .allTabs: return "Close All Tabs"
        case .window: return "Close Window"
        }
    }

    var title: LocalizedStringKey {
        switch self {
        case .tab: return "Close Tab"
        case .allTabs: return "Close All Tabs"
        case .window: return "Close Window"
        }
    }

    var shortcut: KeyboardShortcut? {
        switch self {
        case .tab: return MenuShortcutSpec.closeTab.shortcut
        case .allTabs: return nil
        case .window: return MenuShortcutSpec.closeWindow.shortcut
        }
    }

    /// ⌘W 只在没有任何可关闭窗口时禁用；选中标签为空时仍由路由器关闭窗口。
    func isEnabled(application: ApplicationWorkspace) -> Bool {
        switch self {
        case .tab, .window:
            return application.hasKeyWindow || NSApp?.keyWindow != nil
        case .allTabs:
            if application.activeStandalone != nil { return false }
            return !(application.active?.workspace ?? application.initial.workspace).tabs.isEmpty
        }
    }

    func isEnabled(application: ApplicationWorkspace, keyWindow: NSWindow?) -> Bool {
        switch self {
        case .tab, .window: return keyWindow != nil
        case .allTabs: return isEnabled(application: application)
        }
    }

    func perform(application: ApplicationWorkspace) {
        switch self {
        case .tab:
            CloseCommandRouter.perform(in: application)
        case .allTabs:
            guard application.activeStandalone == nil else { return }
            (application.active?.workspace ?? application.initial.workspace).closeAllTabs()
        case .window:
            NSApp.keyWindow?.performClose(nil)
        }
    }
}

/// 顶栏主菜单在不同窗口模式（文件夹模式 / 独立轻量单文件模式）下的启用态单一真源。
@MainActor
struct HortusCommandAvailability: Equatable {
    let isStandalone: Bool
    let canNewNote: Bool
    let canNewFolder: Bool
    let canCloseAllTabs: Bool
    let canSave: Bool
    let canAlignTableSource: Bool
    let canQuickOpen: Bool
    let canSearchNotes: Bool
    let canToggleView: Bool
    let isReading: Bool
    let canToggleSourceMode: Bool
    let isSourceMode: Bool
    let canFocusDiagram: Bool
    let canShowAgent: Bool
    let canShowTerminal: Bool
    let canClearTerminal: Bool
    let canSendNotePathToTerminal: Bool
    let canSendSelectionToTerminal: Bool
    let canNewShell: Bool
    let canToggleLeftSidebar: Bool
    let canToggleRightSidebar: Bool
    let canResetLayout: Bool
    let canOpenContainingFolder: Bool
    let canRevealInFinder: Bool
    let canCopyMarkdownSource: Bool
    let canFormat: Bool
    let canShowPanels: Bool
    let canNewAgentSession: Bool
    let canAttachCurrentNoteToAgent: Bool
    let canAttachSelectionToAgent: Bool

    init(application: ApplicationWorkspace) {
        let record = application.active ?? application.initial
        let workspace = record.workspace
        let standalone = application.activeStandalone
        let format = MarkdownMenuTarget(application: application)
        let selection = standalone == nil
            ? SendToTerminalSelection.current(in: workspace, window: record.window ?? NSApp?.keyWindow)
            : nil
        canOpenContainingFolder = standalone?.canOpenContainingFolder == true
        canRevealInFinder = application.finderRevealURL != nil
        canCopyMarkdownSource = format.canCopyMarkdownSource
        canFormat = format.canFormat
        canShowPanels = standalone == nil
        canNewAgentSession = standalone == nil && workspace.root != nil
        canAttachCurrentNoteToAgent = standalone == nil && workspace.current != nil
        canAttachSelectionToAgent = canAttachCurrentNoteToAgent && SendToTerminalSelection.isAgentSelection(selection)
        if let standalone {
            isStandalone = true
            canNewNote = false
            canNewFolder = false
            canCloseAllTabs = false
            canSave = true
            canAlignTableSource = standalone.canAlignTableSource && format.canFormatBlocks
            canQuickOpen = false
            canSearchNotes = false
            canToggleView = true
            isReading = standalone.document.reading
            canToggleSourceMode = standalone.canToggleSourceMode
            isSourceMode = standalone.isCurrentSourceMode
            canFocusDiagram = standalone.canFocusDiagram
            canShowAgent = false
            canShowTerminal = false
            canClearTerminal = false
            canSendNotePathToTerminal = false
            canSendSelectionToTerminal = false
            canNewShell = false
            canToggleLeftSidebar = false
            canToggleRightSidebar = standalone.canToggleOutline
            canResetLayout = false
        } else {
            isStandalone = false
            canNewNote = workspace.root != nil
            canNewFolder = workspace.root != nil
            canCloseAllTabs = !workspace.tabs.isEmpty
            canSave = workspace.current?.document != nil
            canAlignTableSource = workspace.canAlignTableSource && format.canFormatBlocks
            canQuickOpen = true
            canSearchNotes = true
            canToggleView = workspace.current?.document != nil
            isReading = workspace.current?.document?.reading == true
            canToggleSourceMode = workspace.canToggleSourceMode
            isSourceMode = workspace.isCurrentSourceMode
            canFocusDiagram = workspace.canFocusDiagram
            canShowAgent = true
            canShowTerminal = true
            canClearTerminal = workspace.currentTerminalSession?.state == .running
            canSendNotePathToTerminal = workspace.current != nil
            canSendSelectionToTerminal = workspace.current != nil && selection != nil
            canNewShell = workspace.root != nil
            canToggleLeftSidebar = true
            canToggleRightSidebar = true
            canResetLayout = true
        }
    }
}

/// SwiftUI 命令保留 action，只同步 AppKit 菜单项的启用状态；直接替换 SwiftUI
/// 菜单项的 target/action 会在 SwiftUI 更新图时崩溃。
@MainActor
enum UndoMenuState {
    private static var refreshScheduled = false

    static func scheduleRefresh() {
        guard !refreshScheduled else { return }
        refreshScheduled = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
            refreshScheduled = false
            refresh()
        }
    }

    static func refresh() {
        let undo = UndoCommandRouter.canUndo()
        let redo = UndoCommandRouter.canRedo()
        func visit(_ menu: NSMenu) {
            for item in menu.items {
                if item.keyEquivalent.lowercased() == "z", item.keyEquivalentModifierMask.contains(.command) {
                    let shifted = item.keyEquivalentModifierMask.contains(.shift)
                    let enabled = shifted ? redo : undo
                    if item.isEnabled != enabled { item.isEnabled = enabled }
                }
                if let submenu = item.submenu { visit(submenu) }
            }
        }
        if let main = NSApp.mainMenu { visit(main) }
    }
}

@main
struct HortusApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var application = ApplicationWorkspace()
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    var body: some Scene {
        let open = openWindow
        let openSettingsAction = openSettings
        let _ = delegate.application = application
        let _ = delegate.presentInitialWindow = { open(id: "main") }
        let _ = application.showMainWindow = { open(id: "main") }
        let _ = application.showWindow = { id in open(id: "vault", value: id) }
        let _ = application.showStandaloneWindow = { id in open(id: "standalone", value: id) }
        let _ = application.openSettingsHandler = { openSettingsAction() }
        // 所有窗口都由应用请求创建；首窗在启动完成时打开，附加窗与轻量单文件窗按记录标识打开。
        Window("Hortus", id: "main") {
            VaultWindowRoot(application: application, record: application.initial, delegate: delegate)
        }
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .defaultSize(width: 1320, height: 840)
        .windowToolbarStyle(.unified(showsTitle: false))
        .handlesExternalEvents(matching: [])
        .commands { HortusCommands(application: application, delegate: delegate) }

        WindowGroup("Hortus", id: "vault", for: String.self) { $id in
            if let record = application.record(id) {
                VaultWindowRoot(application: application, record: record, delegate: delegate)
            }
        }
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .defaultSize(width: 1320, height: 840)
        .windowToolbarStyle(.unified(showsTitle: false))
        .handlesExternalEvents(matching: [])
        .commandsRemoved()

        WindowGroup("Hortus", id: "standalone", for: String.self) { $id in
            if let controller = application.standaloneRecord(id) {
                StandaloneWindowRoot(application: application, controller: controller)
                    .background(InspectionWindowProbe())
            }
        }
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .defaultSize(
            width: StandaloneToolbarLayout.defaultWindowWidth,
            height: StandaloneToolbarLayout.defaultWindowHeight
        )
        .windowToolbarStyle(.unified(showsTitle: false))
        .handlesExternalEvents(matching: [])
        .commandsRemoved()

        Settings {
            SettingsView(application: application)
                .background(InspectionWindowProbe())
        }
    }
}

private struct HortusCommands: Commands {
    @Bindable var application: ApplicationWorkspace
    let delegate: AppDelegate
    private var workspace: Workspace { application.active?.workspace ?? application.initial.workspace }
    private var layout: Layout { application.active?.layout ?? application.initial.layout }
    private var standalone: StandaloneDocumentController? { application.activeStandalone }

    var body: some Commands {
        let availability = HortusCommandAvailability(application: application)
        let format = MarkdownMenuTarget(application: application)
        CommandGroup(replacing: .appInfo) {
            Button("About Hortus") { delegate.showAboutPanel() }
        }
        CommandGroup(replacing: .undoRedo) {
            Button("Undo") {
                UndoCommandRouter.undo()
                UndoMenuState.scheduleRefresh()
            }
            .keyboardShortcut("z", modifiers: .command)
            Button("Redo") {
                UndoCommandRouter.redo()
                UndoMenuState.scheduleRefresh()
            }
            .keyboardShortcut("z", modifiers: [.command, .shift])
        }
        CommandGroup(replacing: .newItem) {
            Button("New Note…") {
                guard standalone == nil else { return }
                workspace.requestNewNote()
            }
            .keyboardShortcut("n", modifiers: .command)
            .disabled(!availability.canNewNote)
            Button("New Folder…") {
                guard standalone == nil else { return }
                workspace.requestNewFolder()
            }
            .keyboardShortcut("n", modifiers: [.command, .shift])
            .disabled(!availability.canNewFolder)
            Divider()
            Button("Open Folder…") { application.chooseFolder() }
                .keyboardShortcut("o", modifiers: .command)
            Button("Open File…") { application.chooseFiles() }
                .keyboardShortcut("o", modifiers: [.shift, .command])
            Button("Open Containing Folder") {
                if let standalone { Task { await standalone.openContainingFolder() } }
            }
            .disabled(!availability.canOpenContainingFolder)
            Menu("Recent") {
                if application.recent.isEmpty {
                    Button("No recently opened folders") {}
                        .disabled(true)
                } else {
                    ForEach(RecentFolderMenuFormatting.displayItems(for: application.recent)) { recent in
                        Button(recent.title) { Task { await application.openFolder(recent.path) } }
                    }
                    Divider()
                    Button("Clear Recent") { application.clearRecent() }
                }
            }
            Divider()
            Button("Reveal in Finder") { application.revealInFinder() }
                .disabled(!availability.canRevealInFinder)
            Divider()
            Button(CloseMenuCommand.tab.title) { CloseMenuCommand.tab.perform(application: application) }
                .keyboardShortcut(CloseMenuCommand.tab.shortcut)
                .disabled(!CloseMenuCommand.tab.isEnabled(application: application))
            Button(CloseMenuCommand.allTabs.title) { CloseMenuCommand.allTabs.perform(application: application) }
                .disabled(!CloseMenuCommand.allTabs.isEnabled(application: application))
            Button(CloseMenuCommand.window.title) { CloseMenuCommand.window.perform(application: application) }
                .keyboardShortcut(CloseMenuCommand.window.shortcut)
                .disabled(!CloseMenuCommand.window.isEnabled(application: application))
        }
        CommandGroup(after: .newItem) {
            Button("Save") {
                if let standalone {
                    standalone.saveCurrent()
                } else {
                    workspace.saveCurrent()
                }
            }
            .keyboardShortcut("s", modifiers: .command)
            .disabled(!availability.canSave)
        }
        CommandGroup(replacing: .saveItem) {}
        CommandGroup(after: .textEditing) {
            Button("Copy Markdown Source") { format.copyMarkdownSource() }
                .disabled(!availability.canCopyMarkdownSource)
            Menu("Find") {
                Button("Find…") { EditorFind.perform(.showFindInterface) }
                    .keyboardShortcut("f", modifiers: .command)
                Button("Find and Replace…") { EditorFind.perform(.showReplaceInterface) }
                    .keyboardShortcut(MenuShortcutSpec.findAndReplace.shortcut)
                Button("Find Next") { EditorFind.perform(.nextMatch) }
                    .keyboardShortcut("g", modifiers: .command)
                Button("Find Previous") { EditorFind.perform(.previousMatch) }
                    .keyboardShortcut("g", modifiers: [.shift, .command])
                Divider()
                Button(L10n.string("Quick Open")) {
                    guard standalone == nil else { return }
                    workspace.presentQuickOpen()
                }
                .keyboardShortcut("p", modifiers: .command)
                .disabled(!availability.canQuickOpen)
                Button(L10n.string("Search Notes")) {
                    guard standalone == nil else { return }
                    workspace.showSearchPanel()
                }
                .keyboardShortcut("f", modifiers: [.shift, .command])
                .disabled(!availability.canSearchNotes)
            }
        }
        CommandGroup(replacing: .textFormatting) {
            MarkdownMenuCommands(target: format)
        }
        CommandGroup(after: .toolbar) {
            Button(availability.isReading ? "Switch to Editing" : "Switch to Reading") {
                if let standalone {
                    standalone.toggleView()
                } else {
                    workspace.toggleView()
                }
            }
            .keyboardShortcut("e", modifiers: .command)
            .disabled(!availability.canToggleView)
            Toggle(L10n.string("Source Mode"), isOn: Binding(
                get: { availability.isSourceMode },
                set: { _ in
                    if let standalone {
                        standalone.toggleSourceMode()
                    } else {
                        workspace.toggleSourceMode()
                    }
                }
            ))
            .keyboardShortcut("/", modifiers: .command)
            .disabled(!availability.canToggleSourceMode)
            Button(L10n.string("Focus Diagram")) {
                if let standalone {
                    standalone.toggleFocusMode()
                } else {
                    workspace.toggleFocusMode()
                }
            }
            .keyboardShortcut("d", modifiers: [.shift, .command])
            .disabled(!availability.canFocusDiagram)
            Divider()
            Toggle("Left Sidebar", isOn: shown(.left))
                .keyboardShortcut("s", modifiers: [.control, .command])
                .disabled(!availability.canToggleLeftSidebar)
            Toggle("Right Sidebar", isOn: rightSidebarShown())
                .keyboardShortcut("i", modifiers: [.option, .command])
                .disabled(!availability.canToggleRightSidebar)
            Toggle(L10n.string("Format Toolbar"), isOn: Binding(
                get: { application.showFormatToolbar },
                set: { application.applyShowFormatToolbar($0) }
            ))
            .keyboardShortcut("b", modifiers: [.option, .command])
            Toggle("Show Toolbar Labels", isOn: Binding(
                get: { application.showToolbarLabels },
                set: { application.applyShowToolbarLabels($0) }
            ))
            Divider()
            Menu("Show Panel") {
                ForEach(Workspace.menuPanels) { panel in
                    Button(panel.title) { workspace.showMenuPanel(panel) }
                        .disabled(!availability.canShowPanels)
                }
            }
            Divider()
            Button("Reset Layout") {
                guard standalone == nil else { return }
                workspace.resetLayout()
            }
            .disabled(!availability.canResetLayout)
        }
        CommandMenu("Tools") {
            Button(L10n.string("Show Agent")) {
                guard standalone == nil else { return }
                workspace.showAgentPanel()
            }
            .keyboardShortcut("a", modifiers: [.shift, .command])
            .disabled(!availability.canShowAgent)
            Button("New Agent Session") { workspace.newAgentSessionFromMenu() }
                .disabled(!availability.canNewAgentSession)
            Button("Attach Current Note to Agent") { workspace.attachCurrentNoteToAgentFromMenu() }
                .disabled(!availability.canAttachCurrentNoteToAgent)
            Button(L10n.string("Attach Selection to Agent")) {
                workspace.attachSelectionToAgentFromMenu(window: NSApp.keyWindow)
            }
            .disabled(!availability.canAttachSelectionToAgent)
            Divider()
            Button(L10n.string("Show Terminal")) {
                guard standalone == nil else { return }
                workspace.showTerminal()
            }
            .keyboardShortcut("`", modifiers: .control)
            .disabled(!availability.canShowTerminal)
            Button(L10n.string("New Terminal")) {
                guard standalone == nil else { return }
                workspace.addShell(to: layout.defaultTerminalGroupID)
            }
            .keyboardShortcut("t", modifiers: .command)
            .disabled(!availability.canNewShell)
            Button(L10n.string("Clear Terminal")) {
                guard standalone == nil else { return }
                workspace.clearTerminal()
            }
            .keyboardShortcut("k", modifiers: .command)
            .disabled(!availability.canClearTerminal)
            Button(L10n.string("Send Note Path to Terminal")) {
                guard standalone == nil else { return }
                workspace.sendActiveNotePathToTerminal()
            }
            .keyboardShortcut("l", modifiers: [.control, .command])
            .disabled(!availability.canSendNotePathToTerminal)
            Button(L10n.string("Send Selection to Terminal")) {
                guard standalone == nil else { return }
                workspace.sendCurrentSelectionToTerminal(window: NSApp.keyWindow)
            }
            .keyboardShortcut("l", modifiers: [.control, .command, .shift])
            .disabled(!availability.canSendSelectionToTerminal)
            Divider()
            Button(L10n.string("Link Command Line Tool")) { workspace.installCLISymlinkFromMenu() }
            Button(L10n.string("Copy MCP Configuration")) { workspace.copyMCPConfigurationFromMenu() }
        }
        CommandGroup(replacing: .help) {
            Button("Hortus on GitHub") { delegate.helpMenuActions.open(.repository) }
            Button("Report an Issue…") { delegate.helpMenuActions.open(.issues) }
            Divider()
            Button("View License") { delegate.helpMenuActions.open(.license) }
                .disabled(delegate.helpMenuActions.url(for: .license) == nil)
            Button("Third-Party Licenses") { delegate.helpMenuActions.open(.thirdPartyLicenses) }
                .disabled(delegate.helpMenuActions.url(for: .thirdPartyLicenses) == nil)
        }
    }

    private func shown(_ region: Region) -> Binding<Bool> {
        Binding(get: { standalone == nil && layout.isShown(region) }, set: { shown in
            guard standalone == nil else { return }
            if shown != layout.isShown(region) { workspace.toggleRegion(region) }
        })
    }

    private func rightSidebarShown() -> Binding<Bool> {
        Binding(get: {
            if let standalone {
                return standalone.outlineVisible && standalone.canToggleOutline
            }
            return layout.isShown(.right)
        }, set: { shown in
            if let standalone {
                guard standalone.canToggleOutline else { return }
                if shown != standalone.outlineVisible { standalone.toggleOutline() }
            } else if shown != layout.isShown(.right) {
                workspace.toggleRegion(.right)
            }
        })
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    var application: ApplicationWorkspace?
    var helpMenuActions = HelpMenuActions()

    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        application.map { DockMenuBuilder.buildMenu(for: $0) }
    }

    var presentInitialWindow: (() -> Void)?
    /// 显式自检只针对启动窗口；退出提示使用 ApplicationWorkspace.terminationHost。
    var inspectionWorkspace: Workspace? { application?.initial.workspace }
    var inspectionLayout: Layout? { application?.initial.layout }
    /// SwiftUI 不重建 CommandMenu 的图块状态；菜单可用性跟随当前窗口的库或独立轻量窗，经防抖与弱引用缓存避免高频主菜单递归遍历。
    private func scheduleSyncFocusDiagramMenu() {
        FocusMenuState.scheduleSync { [weak self] in
            guard let application = self?.application else { return false }
            if let standalone = application.activeStandalone {
                return standalone.canFocusDiagram
            }
            let workspace = application.active?.workspace ?? application.initial.workspace
            return workspace.canFocusDiagram
        }
    }
    var ready = false
    private let termination = TerminationGate()
    /// 用户已明确放弃未保存的正文；之后的 terminate 不再拦截。
    private var allowTermination = false
    private var confirmedActiveTasksForTermination = false
    private var didFinishLaunching = false
    private var launchDecided = false
    private var pendingOpenURLs: [URL] = []
    private var launchEvent: LaunchEventKind = .other
    private var inspectionDeadline: DispatchWorkItem?
    private var inspectionStarted = false
    private var launchTime = ContinuousClock.now
    private var formatShortcutMonitor: Any?
    private var focusObserver: NSObjectProtocol?
    private var toolbarFocusObserver: NSObjectProtocol?
    private var settingsFocusGuard: ToolbarFocusGuard?
    private weak var settingsGuardedWindow: NSWindow?
    private var commandAvailabilityObservers: [NSObjectProtocol] = []
    private var agentInspectionRequested: Bool {
        #if DEBUG
        return ProcessInfo.processInfo.arguments.contains { $0.hasPrefix("--agent-") }
        #else
        return false
        #endif
    }

    private var toolTabsInspectionRequested: Bool {
        #if DEBUG
        return ProcessInfo.processInfo.arguments.contains { $0.hasPrefix("--tool-tabs-inspection=") }
        #else
        return false
        #endif
    }

    /// 专注模式自检入口只在调试二进制里登记；Release 不出现参数字面量。
    private var focusInspectionRequested: Bool {
        #if DEBUG
        return ProcessInfo.processInfo.arguments.contains { $0.hasPrefix(DiagramFocusInspection.argumentPrefix) }
        #else
        return false
        #endif
    }

    private var toolLabelInspectionRequested: Bool {
        #if DEBUG
        return ProcessInfo.processInfo.arguments.contains { $0.hasPrefix("--tool-label-inspection=") }
        #else
        return false
        #endif
    }

    private var fileOpsInspectionRequested: Bool {
        #if DEBUG
        return ProcessInfo.processInfo.arguments.contains { $0.hasPrefix("--file-ops-inspection=") }
        #else
        return false
        #endif
    }

    private var knowledgeInspectionRequested: Bool {
        #if DEBUG
        return ProcessInfo.processInfo.arguments.contains { $0.hasPrefix(KnowledgeUIInspection.argumentPrefix) }
        #else
        return false
        #endif
    }

    private var embedsInspectionRequested: Bool {
        #if DEBUG
        return ProcessInfo.processInfo.arguments.contains { $0.hasPrefix(EmbedsInspection.argumentPrefix) }
        #else
        return false
        #endif
    }

    func showAboutPanel() {
        let info = Bundle.main.infoDictionary ?? [:]
        let version = info["CFBundleShortVersionString"] as? String ?? "1.5.1"
        let build = info["CFBundleVersion"] as? String ?? ""
        // 居中和标题对齐；显式用 labelColor，否则深色模式下默认黑字看不清
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = .center
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
            .foregroundColor: NSColor.labelColor,
            .paragraphStyle: paragraph,
        ]
        let repository = "https://github.com/groundgrounder/Hortus"
        let credits = NSMutableAttributedString(
            string: "\(L10n.string("Licensed under AGPL-3.0-only."))\n",
            attributes: attributes)
        var link = attributes
        link[.link] = URL(string: repository)
        credits.append(NSAttributedString(string: repository, attributes: link))
        // 包里的许可证原文和第三方许可证声明，点开用系统默认的文本应用查看
        let files = [("License", "LICENSE"), ("Third-Party Licenses", "ThirdPartyNotices")].compactMap { title, name in
            Bundle.main.url(forResource: name, withExtension: "txt").map { (L10n.string(title), $0) }
        }
        for (index, (title, url)) in files.enumerated() {
            credits.append(NSAttributedString(string: index == 0 ? "\n" : "  ·  ", attributes: attributes))
            var file = attributes
            file[.link] = url
            credits.append(NSAttributedString(string: title, attributes: file))
        }
        let existingWindowNumbers = Set(NSApp.windows.map(\.windowNumber))
        NSApp.orderFrontStandardAboutPanel(options: [
            .applicationName: "Hortus",
            .applicationVersion: "v\(version)",
            .version: build,
            .credits: credits,
        ])
        if InspectionWindowPolicy.isBackground {
            for window in NSApp.windows where !existingWindowNumbers.contains(window.windowNumber) {
                InspectionWindowPolicy.present(window)
            }
        }
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        launchEvent = LaunchEventKind.current()
        InspectionWindowPolicy.configureApplication()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSWindow.allowsAutomaticWindowTabbing = false
        InspectionWindowPolicy.configureApplication()
        let args = ProcessInfo.processInfo.arguments
        if args.contains("--dark") { NSApp.appearance = NSAppearance(named: .darkAqua) }
        if args.contains("--light") { NSApp.appearance = NSAppearance(named: .aqua) }
        if args.contains("--simulate-high-contrast") { NSApp.appearance = NSAppearance(named: .aqua) }
        if args.contains("--inspect-show-diagram-focus") { DiagramView.alwaysShowFocusButtonForInspection = true }
        DiagramInspection.startScrollStabilityRecorder(arguments: args)
        EditorCommandInspection.start(arguments: args)
        #if DEBUG
        MenuBarInspection.schedule(arguments: args) { [weak self] in
            guard let self else { return false }
            return self.ready || self.application?.activeStandalone != nil
        }
        #endif
        formatShortcutMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            nonisolated(unsafe) let keyEvent = event
            let handled = MainActor.assumeIsolated {
                guard let application = self?.application else { return false }
                return FormatMenuShortcuts.route(
                    keyEvent, in: NSApp.mainMenu, target: MarkdownMenuTarget(application: application),
                    firstResponder: NSApp.keyWindow?.firstResponder
                )
            }
            return handled ? nil : event
        }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification,
                     NSWindow.willCloseNotification,
                     NSWindow.didUpdateNotification, NSText.didChangeNotification,
                     NSTextView.didChangeSelectionNotification,
                     NSMenu.didChangeItemNotification] {
            commandAvailabilityObservers.append(NotificationCenter.default.addObserver(
                forName: name, object: nil, queue: .main
            ) { [weak self] note in
                let menuChanged = note.name == NSMenu.didChangeItemNotification
                MainActor.assumeIsolated {
                    switch name {
                    case NSWindow.didBecomeKeyNotification:
                        self?.application?.syncKeyWindow()
                    case NSWindow.didResignKeyNotification, NSWindow.willCloseNotification:
                        // 通知发出后 AppKit 才可能更新 keyWindow 或选出接替窗口。
                        DispatchQueue.main.async { [weak self] in self?.application?.syncKeyWindow() }
                    default: break
                    }
                    if menuChanged { FocusMenuState.invalidateCache() }
                    UndoMenuState.scheduleRefresh()
                    self?.scheduleSyncFocusDiagramMenu()
                    SendToTerminalMenuState.scheduleRefresh()
                }
            })
        }
        focusObserver = NotificationCenter.default.addObserver(forName: NSWindow.didResignKeyNotification, object: nil, queue: .main) { [weak self] note in
            nonisolated(unsafe) let object = note.object
            Task { @MainActor in
                guard let window = object as? NSWindow, let application = self?.application else { return }
                if let workspace = application.records.first(where: { $0.window === window })?.workspace {
                    await workspace.saveAllDocuments()
                } else if let standalone = application.standaloneRecords.first(where: { $0.window === window }) {
                    await standalone.saveAllDocuments()
                }
            }
        }
        toolbarFocusObserver = NotificationCenter.default.addObserver(forName: NSWindow.didBecomeKeyNotification, object: nil, queue: .main) { [weak self] note in
            // 观察者在主队列上回调；窗口对象只在主线程使用。
            nonisolated(unsafe) let object = note.object
            MainActor.assumeIsolated {
                guard let self, let window = object as? NSWindow, let application = self.application else { return }
                if let record = application.records.first(where: { $0.window === window }) {
                    if record.focusGuard == nil {
                        record.focusGuard = ToolbarFocusGuard(window: window)
                    } else {
                        record.focusGuard?.sweepIfNeeded()
                    }
                } else if let standalone = application.standaloneRecords.first(where: { $0.window === window }) {
                    if standalone.focusGuard == nil {
                        standalone.focusGuard = ToolbarFocusGuard(window: window)
                    } else {
                        standalone.focusGuard?.sweepIfNeeded()
                    }
                } else if window.styleMask.contains(.titled), !(window is NSPanel) {
                    if self.settingsGuardedWindow !== window || self.settingsFocusGuard == nil {
                        self.settingsGuardedWindow = window
                        self.settingsFocusGuard = ToolbarFocusGuard(window: window, mode: .settings)
                    } else {
                        self.settingsFocusGuard?.sweepIfNeeded()
                    }
                }
            }
        }
        didFinishLaunching = true
        let cliTargets = OpenTargetParser.parse(arguments: args)
        let explicitFolderOrInspection = OpenTargetParser.hasExplicitFolderOrInspectionLaunch(arguments: args)
        let queuedOpenURLs = pendingOpenURLs
        pendingOpenURLs.removeAll()
        let disposition = LaunchDisposition.decide(
            event: launchEvent,
            hasExplicitFolderTarget: explicitFolderOrInspection,
            hasCommandLineTargets: !cliTargets.isEmpty,
            hasQueuedDocuments: !queuedOpenURLs.isEmpty
        )
        switch disposition {
        case .openFolder:
            launchFolderMode()
            if !queuedOpenURLs.isEmpty, let application {
                Task { @MainActor in
                    _ = await application.openExternalURLs(queuedOpenURLs)
                }
            }
        case .openDocuments:
            launchDecided = true
            launchWithTargets(cliTargets + queuedOpenURLs)
        case .waitForOpenDocuments:
            // Finder 的 open documents 事件稍后通过 application(_:open:) 到达。
            // 在回调到达前不创建主窗，避免恢复文件夹会话或抬高旧窗口。
            break
        }

        var terminalFontInspection = false
        var sendToTerminalInspection = false
        #if DEBUG
        terminalFontInspection = TerminalFontInspection.requested
        sendToTerminalInspection = SendToTerminalInspection.requested
        #endif
        guard sendToTerminalInspection || terminalFontInspection || agentInspectionRequested || toolTabsInspectionRequested || toolLabelInspectionRequested || fileOpsInspectionRequested || focusInspectionRequested || knowledgeInspectionRequested || embedsInspectionRequested || args.contains(where: { $0.hasPrefix("--reading-inspection=") || $0.hasPrefix("--snapshot=") || $0.hasPrefix("--about-snapshot=") || $0.hasPrefix("--metrics=") || $0.hasPrefix("--search-performance=") || $0.hasPrefix("--edit-inspection=") || $0.hasPrefix("--diagram-inspection=") || $0.hasPrefix("--diagram-scroll-stability=") || $0.hasPrefix("--toolbar-inspection=") || $0.hasPrefix(M33aInspection.argument) || $0.hasPrefix("--terminal-inspection=") || $0.hasPrefix("--terminal-idle=") || ($0 == "--inspect-fullscreen" || $0 == "--inspect-fullscreen-top") }) else { return }
        // 自检只设置两次一次性唤醒，其余等待由界面状态变更触发。
        let deadline = DispatchWorkItem { fputs("Hortus 自检超时\n", stderr); exit(2) }
        inspectionDeadline = deadline
        application?.inspectionInProgress = true
        let stabilityInspection = args.contains { $0.hasPrefix("--diagram-scroll-stability=") }
        let deadlineSeconds = embedsInspectionRequested ? 120.0 : (agentInspectionRequested ? 60.0 : (stabilityInspection ? 30 : 15))
        DispatchQueue.main.asyncAfter(deadline: .now() + deadlineSeconds, execute: deadline)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in self?.inspectWhenReady() }
    }

    func application(_ sender: NSApplication, open urls: [URL]) {
        guard !urls.isEmpty else { return }
        if !didFinishLaunching {
            pendingOpenURLs.append(contentsOf: urls)
            return
        }
        if !launchDecided {
            launchDecided = true
            launchWithTargets(urls)
            return
        }
        guard let application else { return }
        Task { @MainActor [weak self] in
            _ = await application.openExternalURLs(urls)
            application.syncKeyWindow()
            UndoMenuState.scheduleRefresh()
            self?.scheduleSyncFocusDiagramMenu()
            SendToTerminalMenuState.scheduleRefresh()
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        guard !flag, let application, !application.hasAnyOpenWindow else { return true }
        launchDecided = true
        application.mainWindowPresented = true
        presentInitialWindow?()
        InspectionWindowPolicy.activateAppIfNeeded()
        return true
    }

    private func launchFolderMode() {
        guard !launchDecided else { return }
        launchDecided = true
        application?.mainWindowPresented = true
        presentInitialWindow?()
        InspectionWindowPolicy.activateAppIfNeeded()
        if InspectionWindowPolicy.isBackground {
            InspectionWindowPolicy.prepareWindow(application?.initial.window)
        }
        application?.syncKeyWindow()
        UndoMenuState.scheduleRefresh()
    }

    private func launchWithTargets(_ urls: [URL]) {
        guard let application else { return }
        let snapshotRequested = ProcessInfo.processInfo.arguments.contains { $0.hasPrefix("--snapshot=") }
        Task { @MainActor [weak self] in
            _ = await application.openExternalURLs(urls)
            guard let self else { return }
            if !application.hasAnyOpenWindow && !snapshotRequested {
                NSApp.terminate(nil)
                return
            }
            application.syncKeyWindow()
            UndoMenuState.scheduleRefresh()
            self.scheduleSyncFocusDiagramMenu()
            SendToTerminalMenuState.scheduleRefresh()
            if snapshotRequested {
                self.ready = true
                self.inspectWhenReady()
            }
        }
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        application?.syncKeyWindow()
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        requestTermination(
            reply: { sender.reply(toApplicationShouldTerminate: $0) },
            retry: { sender.terminate(nil) }
        )
    }

    func requestTermination(reply: @escaping (Bool) -> Void,
                            retry: @escaping @MainActor @Sendable () -> Void) -> NSApplication.TerminateReply {
        guard let application else { return .terminateNow }
        let host = application.terminationHost
        if !confirmedActiveTasksForTermination, inspectionDeadline == nil, !application.skipsActiveTaskPrompts {
            let summary = application.activeTasks
            if !summary.isEmpty {
                guard application.confirmActiveTasks(summary, action: .quit, host: host) else { return .terminateCancel }
                confirmedActiveTasksForTermination = true
            }
        }
        // 用户已放弃未保存的正文时跳过文档阶段，但终端、监听与会话仍照常清理。
        let abandoned = allowTermination
        let folderTitles = application.records.flatMap { record in
            record.workspace.tabs.map { (record.workspace.root ?? record.id) + "/" + $0.path }
        }
        let standaloneTitles = application.standaloneRecords.map(\.displayPath)
        termination.begin(
            documentTitles: folderTitles + standaloneTitles,
            documents: { completion in
                if abandoned { completion([]) } else { application.prepareShutdown(completion: completion) }
            },
            cleanup: { completion in application.beginShutdownCleanup(completion: completion) }
        ) { [weak self] outcome in
            switch outcome {
            case .allowed:
                reply(true)
            case .blocked(let unsaved):
                reply(false)
                // 必须先答复 false；terminateLater 的嵌套事件循环不调度 MainActor 任务。
                DispatchQueue.main.async { [weak self] in
                    self?.handleBlockedTermination(unsaved, host: host, application: application, retry: retry)
                }
            }
        }
        return .terminateLater
    }

    private func handleBlockedTermination(_ unsaved: [String], host: Workspace, application: ApplicationWorkspace,
                                          retry: @escaping @MainActor @Sendable () -> Void) {
        switch host.decideUnsaved(unsaved, quitting: true) {
        case .retry:
            retry()
        case .discard:
            // 用户明确放弃：清理这些文档的恢复稿，然后不再拦截后续 terminate。
            allowTermination = true
            let group = DispatchGroup()
            for record in application.records {
                let root = record.workspace.root ?? record.id
                let paths = record.workspace.tabs.map(\.path).filter { unsaved.contains(root + "/" + $0) }
                group.enter()
                record.workspace.abandonDocuments(paths) { group.leave() }
            }
            for standalone in application.standaloneRecords where unsaved.contains(standalone.displayPath) {
                group.enter()
                standalone.abandonForShutdown { group.leave() }
            }
            group.notify(queue: .main) { retry() }
        case .cancel:
            confirmedActiveTasksForTermination = false
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        !(application?.hasAnyOpenWindow ?? false)
    }

    func inspectWhenReady() {
        guard inspectionDeadline != nil, !inspectionStarted else { return }
        if let application, !application.isFolderSessionActive,
           let standalone = application.standaloneRecords.first {
            let windowReady = standalone.window?.isVisible == true && standalone.document.mountedTextView != nil
            let diagramViews = NSApp.windows.compactMap(\.contentView).flatMap { DiagramInspection.textViews(in: $0) }
            guard windowReady,
                  !diagramViews.contains(where: \.diagramPending),
                  launchTime.duration(to: .now) >= .seconds(1) else {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.inspectWhenReady() }
                return
            }
            inspectionStarted = true
            inspectionDeadline?.cancel()
            Task { await finishStandaloneInspection(standalone) }
            return
        }
        guard let workspace = inspectionWorkspace else { return }
        var terminalFontInspection = false
        var sendToTerminalInspection = false
        #if DEBUG
        terminalFontInspection = TerminalFontInspection.requested
        sendToTerminalInspection = SendToTerminalInspection.requested
        #endif
        let visualInspection = sendToTerminalInspection || terminalFontInspection || agentInspectionRequested || toolTabsInspectionRequested || toolLabelInspectionRequested || fileOpsInspectionRequested || focusInspectionRequested || knowledgeInspectionRequested || embedsInspectionRequested || ProcessInfo.processInfo.arguments.contains {
            $0.hasPrefix("--reading-inspection=") || $0.hasPrefix("--snapshot=") || $0.hasPrefix("--edit-inspection=") || $0.hasPrefix("--diagram-inspection=") || $0.hasPrefix("--diagram-scroll-stability=") || $0.hasPrefix("--toolbar-inspection=") || $0.hasPrefix(M33aInspection.argument) || $0.hasPrefix("--quick-open-query=") || $0.hasPrefix("--search-query=") || $0.hasPrefix("--search-performance=") || $0.hasPrefix("--terminal-inspection=") || $0.hasPrefix("--terminal-idle=") || $0 == "--inspect-fullscreen" || $0 == "--inspect-fullscreen-top"
        }
        let settled = withObservationTracking {
            ready && !workspace.scanning && !workspace.opening && !workspace.tabs.contains(where: \.loading)
                && (visualInspection || workspace.root == nil || workspace.entries.isEmpty || workspace.scanDisplayMilliseconds != nil)
        } onChange: { [weak self] in
            Task { @MainActor in self?.inspectWhenReady() }
        }
        let diagramViews = NSApp.windows.compactMap(\.contentView).flatMap { DiagramInspection.textViews(in: $0) }
        // 图的异步排版不在观测范围内；待定时显式重试，避免最后一次状态变化早于排版完成。
        let stabilityInspection = ProcessInfo.processInfo.arguments.contains { $0.hasPrefix("--diagram-scroll-stability=") }
        guard stabilityInspection || !diagramViews.contains(where: \.diagramPending) else {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.inspectWhenReady() }
            return
        }
        guard settled, launchTime.duration(to: .now) >= .seconds(1) else {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.inspectWhenReady() }
            return
        }
        inspectionStarted = true
        inspectionDeadline?.cancel()
        Task { await finishInspection() }
    }

    private func finishStandaloneInspection(_ standalone: StandaloneDocumentController) async {
        let args = ProcessInfo.processInfo.arguments
        do {
            if args.contains("--standalone-style=light") {
                let appearance = NSAppearance(named: .aqua)
                NSApp.appearance = appearance
                standalone.window?.appearance = appearance
            } else if args.contains("--standalone-style=dark") {
                let appearance = NSAppearance(named: .darkAqua)
                NSApp.appearance = appearance
                standalone.window?.appearance = appearance
            }
            if args.contains("--inspect-standalone-outline"), standalone.canToggleOutline {
                standalone.outlineVisible = true
                try await Task.sleep(for: .milliseconds(300))
            }
            if let sizeArg = args.first(where: { $0.hasPrefix("--inspect-window-size=") }),
               let window = standalone.window {
                let parts = String(sizeArg.dropFirst("--inspect-window-size=".count)).split(separator: "x")
                if parts.count == 2, let width = Double(parts[0]), let height = Double(parts[1]) {
                    window.setContentSize(NSSize(width: width, height: height))
                    try await Task.sleep(for: .milliseconds(300))
                }
            }
            InspectionWindowPolicy.present(standalone.window)
            try await Task.sleep(for: .milliseconds(250))
            if let arg = args.first(where: { $0.hasPrefix("--standalone-metrics=") }),
               let window = standalone.window {
                let metrics = M33aInspection.measureStandalone(window, controller: standalone)
                let data = try JSONSerialization.data(withJSONObject: metrics, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst("--standalone-metrics=".count))))
            }
            if let arg = args.first(where: { $0.hasPrefix("--snapshot=") }) {
                try await Self.snapshot(to: String(arg.dropFirst("--snapshot=".count)), window: standalone.window)
            }
            if args.contains("--inspect-hold-open") { return }
            NSApp.terminate(nil)
        } catch {
            fputs("Hortus standalone inspection failed: \(error)\n", stderr)
            exit(1)
        }
    }

    private func finishInspection() async {
        guard let workspace = inspectionWorkspace, let layout = inspectionLayout else { return }
        let args = ProcessInfo.processInfo.arguments
        if let argument = args.first(where: { $0.hasPrefix("--inspect-exit-after=") }),
           let seconds = Double(argument.dropFirst("--inspect-exit-after=".count)), seconds > 0 {
            DispatchQueue.global().asyncAfter(deadline: .now() + seconds) { exit(0) }
        }
        do {
            #if DEBUG
            if let arg = args.first(where: { $0.hasPrefix(SendToTerminalInspection.argumentPrefix) }) {
                let result = try await SendToTerminalInspection.run(workspace: workspace, layout: layout, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst(SendToTerminalInspection.argumentPrefix.count))))
                NSApp.terminate(nil)
                return
            }
            if let arg = args.first(where: { $0.hasPrefix(KnowledgeUIInspection.argumentPrefix) }) {
                let result = try await KnowledgeUIInspection.run(workspace: workspace, layout: layout, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst(KnowledgeUIInspection.argumentPrefix.count))
                try data.write(to: URL(fileURLWithPath: path))
                NSApp.terminate(nil)
                return
            }
            if let arg = args.first(where: { $0.hasPrefix(EmbedsInspection.argumentPrefix) }) {
                let result = try await EmbedsInspection.run(workspace: workspace, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst(EmbedsInspection.argumentPrefix.count))
                try data.write(to: URL(fileURLWithPath: path))
                NSApp.terminate(nil)
                return
            }
            if let arg = args.first(where: { $0.hasPrefix(TerminalFontInspection.argumentPrefix) }) {
                let result = try await TerminalFontInspection.run(workspace: workspace, layout: layout, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst(TerminalFontInspection.argumentPrefix.count))))
                NSApp.terminate(nil)
                return
            }
            #endif
            if let arg = args.first(where: { $0.hasPrefix("--diagram-scroll-stability=") }),
               !args.contains(where: { $0.hasPrefix("--edit-inspection=") }) {
                try await DiagramInspection.scrollStability(workspace: workspace, arguments: args,
                    output: URL(fileURLWithPath: String(arg.dropFirst("--diagram-scroll-stability=".count))))
                NSApp.terminate(nil)
                return
            }
            if let arg = args.first(where: { $0.hasPrefix("--reading-inspection=") }) {
                let result = try await ReadingInspection.run(workspace: workspace, layout: layout, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst("--reading-inspection=".count))
                try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
                if args.contains("--inspect-hold-open") { return }
            }
            if let arg = args.first(where: { $0.hasPrefix("--edit-inspection=") }) {
                let result = try await EditingInspection.run(workspace: workspace, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst("--edit-inspection=".count))
                try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
                if args.contains("--inspect-hold-open") { return }
            }
            #if DEBUG
            if let arg = args.first(where: { $0.hasPrefix(DiagramFocusInspection.argumentPrefix) }) {
                let result = try await DiagramFocusInspection.run(workspace: workspace, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst(DiagramFocusInspection.argumentPrefix.count))
                try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
                if args.contains("--inspect-hold-open") { return }
            }
            if let arg = args.first(where: { $0.hasPrefix("--tool-tabs-inspection=") }) {
                let result = try await ToolTabsInspection.run(workspace: workspace, layout: layout, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst("--tool-tabs-inspection=".count))))
                if args.contains("--inspect-hold-open") { return }
                NSApp.terminate(nil)
                return
            }
            if let arg = args.first(where: { $0.hasPrefix("--tool-label-inspection=") }) {
                let result = try await ToolLabelInspection.run(workspace: workspace, layout: layout, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst("--tool-label-inspection=".count))))
                if args.contains("--inspect-hold-open") { return }
                NSApp.terminate(nil)
                return
            }
            if let arg = args.first(where: { $0.hasPrefix("--agent-launch-inspection=") }) {
                let result = try await AgentInspection.run(workspace: workspace, layout: layout, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst("--agent-launch-inspection=".count))))
            }
            if let arg = args.first(where: { $0.hasPrefix("--file-ops-inspection=") }) {
                let result = try await FileOpsInspection.run(workspace: workspace, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst("--file-ops-inspection=".count))))
                if args.contains("--inspect-hold-open") { return }
                NSApp.terminate(nil)
                return
            }
            #endif
            if let arg = args.first(where: { $0.hasPrefix("--terminal-inspection=") }) {
                let result = try await TerminalInspection.run(workspace: workspace, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst("--terminal-inspection=".count))))
            }
            if let arg = args.first(where: { $0.hasPrefix("--terminal-idle=") }) {
                let result = try await TerminalInspection.idle(workspace: workspace, layout: layout, arguments: args)
                if let shot = args.first(where: { $0.hasPrefix("--snapshot=") }) {
                    try await Task.sleep(for: .milliseconds(300))
                    try await Self.snapshot(to: String(shot.dropFirst("--snapshot=".count)))
                }
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                try data.write(to: URL(fileURLWithPath: String(arg.dropFirst("--terminal-idle=".count))))
                return
            }
            if let arg = args.first(where: { $0.hasPrefix("--diagram-inspection=") }) {
                let result = try await DiagramInspection.run(workspace: workspace, arguments: args)
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst("--diagram-inspection=".count))
                try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
            }
            if (args.contains("--inspect-fullscreen") || args.contains("--inspect-fullscreen-top")),
               let window = NSApp.windows.first(where: \.isVisible) {
                window.toggleFullScreen(nil)
                try await Task.sleep(for: .seconds(3))
                let bounds = CGDisplayBounds(CGMainDisplayID())
                let location = args.contains("--inspect-fullscreen-top")
                    ? CGPoint(x: bounds.midX, y: bounds.minY + 2)
                    : CGPoint(x: bounds.midX, y: bounds.midY)
                CGWarpMouseCursorPosition(location)
                CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: location,
                        mouseButton: .left)?.post(tap: .cghidEventTap)
                try await Task.sleep(for: .seconds(2))
            }
            if let arg = args.first(where: { $0.hasPrefix(M33aInspection.argument) }),
               let record = application?.records.first(where: { $0.workspace === workspace }) {
                let path = String(arg.dropFirst(M33aInspection.argument.count))
                try await M33aInspection.run(record: record, output: URL(fileURLWithPath: path), arguments: args)
                NSApp.terminate(nil)
                return
            }
            if let arg = args.first(where: { $0.hasPrefix("--toolbar-inspection=") }),
               let window = NSApp.windows.first(where: \.isVisible) {
                var result = ToolbarInspection.measure(window: window, layout: layout)
                if args.contains("--inspect-resize") {
                    result["resize_samples"] = try await ToolbarInspection.exerciseLayout(window: window, layout: layout)
                }
                let data = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst("--toolbar-inspection=".count))
                try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
                if args.contains("--inspect-hold") {
                    // 留出外部屏幕截图的时间；只在显式验收参数下运行。
                    try await Task.sleep(for: .seconds(3))
                }
            }
            if let arg = args.first(where: { $0.hasPrefix("--snapshot=") }) {
                if args.contains("--snapshot-end"), let view = DiagramInspection.current(document: workspace.current?.document) {
                    view.scrollRangeToVisible(NSRange(location: view.sourceUTF16Length, length: 0))
                    view.layoutSubtreeIfNeeded(); view.displayIfNeeded()
                }
                try await Self.snapshot(to: String(arg.dropFirst("--snapshot=".count)))
            }
            if let arg = args.first(where: { $0.hasPrefix("--about-snapshot=") }) {
                let existingWindows = Set(NSApp.windows.map(\.windowNumber))
                showAboutPanel()
                try await Task.sleep(for: .milliseconds(500))
                guard let about = NSApp.windows.first(where: { $0.isVisible && !existingWindows.contains($0.windowNumber) }) else {
                    throw CocoaError(.fileWriteUnknown)
                }
                try await Self.snapshot(to: String(arg.dropFirst("--about-snapshot=".count)),
                                        window: about)
                if args.contains("--inspect-hold-open") { return }
            }
            if let arg = args.first(where: { $0.hasPrefix("--metrics=") }) {
                var usage = rusage()
                getrusage(RUSAGE_SELF, &usage)
                let metrics: [String: Any] = [
                    "first_screen_ms": workspace.firstDrawMilliseconds ?? 0,
                    "scan_complete_ms": Double(workspace.scanMicros) / 1000,
                    "scan_display_ms": workspace.scanDisplayMilliseconds ?? 0,
                    "peak_rss_bytes": usage.ru_maxrss,
                    "entries": workspace.entries.count,
                    "notes": workspace.entries.values.filter { !$0.directory }.count,
                    "folders": workspace.entries.values.filter(\.directory).count,
                    "tree_version": workspace.treeVersion,
                    "current_characters": workspace.current?.text.count ?? 0,
                    "tabs": workspace.tabs.map(\.path),
                    "selected": workspace.selected ?? "",
                    "title": workspace.title,
                ]
                let data = try JSONSerialization.data(withJSONObject: metrics, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst("--metrics=".count))
                try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
            }
            if let arg = args.first(where: { $0.hasPrefix("--search-performance=") }) {
                let query = args.first(where: { $0.hasPrefix("--search-performance-query=") })
                    .map { String($0.dropFirst("--search-performance-query=".count)) } ?? "note"
                guard let samples = await workspace.searchPerformanceSamples(fullTextQuery: query),
                      let ready = workspace.searchIndexReadyMilliseconds,
                      let memory = workspace.searchIndexPeakRSSDeltaBytes else {
                    throw CocoaError(.fileReadUnknown)
                }
                let metrics: [String: Any] = [
                    "quick_open_ui_ms": samples.quickOpen,
                    "full_text_ui_ms": samples.fullText,
                    "index_ready_ms": ready,
                    "index_peak_rss_delta_bytes": memory,
                    "notes": workspace.entries.values.filter { !$0.directory }.count,
                    "folders": workspace.entries.values.filter(\.directory).count,
                ]
                let data = try JSONSerialization.data(withJSONObject: metrics, options: [.prettyPrinted, .sortedKeys])
                let path = String(arg.dropFirst("--search-performance=".count))
                try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
                if args.contains("--inspect-hold-open") { return }
            }
            if args.contains("--inspect-slow-shutdown") { workspace.shutdownDelayForInspection = 10 }
            if args.contains("--inspect-hold-open") { return }
            NSApp.terminate(nil)
        } catch {
            #if DEBUG
            if let arg = args.first(where: { $0.hasPrefix("--agent-launch-inspection=") }) {
                DragInspection.append(["event": "error", "message": "\(error)"])
                let path = String(arg.dropFirst("--agent-launch-inspection=".count)) + ".drag.json"
                if let data = try? JSONSerialization.data(withJSONObject: DragInspection.dump(),
                                                          options: [.prettyPrinted, .sortedKeys]) {
                    try? data.write(to: URL(fileURLWithPath: path))
                }
            }
            #endif
            fputs("Hortus 自检失败：\(error)\n", stderr)
            exit(1)
        }
    }

    /// 捕获窗口与 + 菜单的弹出窗口，合成到白底上；不包含桌面或其它应用。
    static func snapshotDisplay(to path: String, around window: NSWindow? = nil) async throws {
        guard let window else { throw CocoaError(.fileWriteUnknown) }
        let content = try await SCShareableContent.currentProcess
        guard let base = content.windows.first(where: { $0.windowID == CGWindowID(window.windowNumber) }) else {
            throw CocoaError(.fileWriteUnknown)
        }
        let menuWindows = Set(NSApp.windows.filter {
            String(describing: type(of: $0)).contains("Menu")
        }.map { CGWindowID($0.windowNumber) })
        let extras = content.windows.filter {
            $0.windowID != base.windowID && menuWindows.contains($0.windowID)
        }
        let scale = NSScreen.screens.first(where: { $0.frame.contains(NSPoint(x: base.frame.midX, y: base.frame.midY)) })?
            .backingScaleFactor ?? 2
        let width = Int(base.frame.width * scale), height = Int(base.frame.height * scale)
        func capture(_ source: SCWindow) async throws -> CGImage {
            let filter = SCContentFilter(desktopIndependentWindow: source)
            let configuration = SCStreamConfiguration()
            configuration.width = Int(source.frame.width * scale)
            configuration.height = Int(source.frame.height * scale)
            configuration.showsCursor = false
            return try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration)
        }
        let baseImage = try await capture(base)
        guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
                                         bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                         isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
                                         bitsPerPixel: 0),
              let context = NSGraphicsContext(bitmapImageRep: rep) else {
            throw CocoaError(.fileWriteUnknown)
        }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        NSColor.white.setFill()
        NSRect(x: 0, y: 0, width: width, height: height).fill()
        NSImage(cgImage: baseImage, size: NSSize(width: width, height: height))
            .draw(in: NSRect(x: 0, y: 0, width: width, height: height))
        for extra in extras {
            let image = try await capture(extra)
            let extraWidth = Int(extra.frame.width * scale), extraHeight = Int(extra.frame.height * scale)
            let x = (extra.frame.minX - base.frame.minX) * scale
            let y = CGFloat(height) - (extra.frame.minY - base.frame.minY + extra.frame.height) * scale
            NSImage(cgImage: image, size: NSSize(width: extraWidth, height: extraHeight))
                .draw(in: NSRect(x: x, y: y, width: CGFloat(extraWidth), height: CGFloat(extraHeight)))
        }
        context.flushGraphics()
        NSGraphicsContext.restoreGraphicsState()
        guard let data = rep.representation(using: .png, properties: [:]) else { throw CocoaError(.fileWriteUnknown) }
        try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
    }

    /// 把多个窗口并排合成到白底上，不包含桌面或其它应用。
    static func snapshotWindows(to path: String, windows: [NSWindow]) async throws {
        guard !windows.isEmpty else { throw CocoaError(.fileWriteUnknown) }
        let content = try await SCShareableContent.currentProcess
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let byID = Dictionary(uniqueKeysWithValues: content.windows.map { ($0.windowID, $0) })
        let ordered = windows.compactMap { byID[CGWindowID($0.windowNumber)] }
        guard ordered.count == windows.count else { throw CocoaError(.fileWriteUnknown) }
        let gap: CGFloat = 24, padding: CGFloat = 24
        let widths = ordered.map { $0.frame.width * scale }
        let heights = ordered.map { $0.frame.height * scale }
        let width = Int(widths.reduce(0, +) + gap * CGFloat(max(0, ordered.count - 1)) + padding * 2)
        let height = Int((heights.max() ?? 0) + padding * 2)
        guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
                                         bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                         isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
                                         bitsPerPixel: 0),
              let context = NSGraphicsContext(bitmapImageRep: rep) else {
            throw CocoaError(.fileWriteUnknown)
        }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        NSColor.white.setFill()
        NSRect(x: 0, y: 0, width: width, height: height).fill()
        var x = padding
        for source in ordered {
            let filter = SCContentFilter(desktopIndependentWindow: source)
            let configuration = SCStreamConfiguration()
            configuration.width = Int(source.frame.width * scale)
            configuration.height = Int(source.frame.height * scale)
            configuration.showsCursor = false
            let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration)
            let size = NSSize(width: source.frame.width * scale, height: source.frame.height * scale)
            NSImage(cgImage: image, size: size).draw(in: NSRect(x: x, y: padding, width: size.width, height: size.height))
            x += size.width + gap
        }
        context.flushGraphics()
        NSGraphicsContext.restoreGraphicsState()
        guard let data = rep.representation(using: .png, properties: [:]) else { throw CocoaError(.fileWriteUnknown) }
        try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
    }

    static func snapshot(to path: String, window: NSWindow? = nil) async throws {
        let delegate = NSApp.delegate as? AppDelegate
        guard let window = window
            ?? delegate?.application?.active?.window
            ?? delegate?.application?.initial.window
            ?? NSApp.keyWindow
            ?? NSApp.windows.first(where: { $0.isVisible && $0.styleMask.contains(.titled) })
            ?? NSApp.windows.first(where: \.isVisible) else {
            throw CocoaError(.fileWriteUnknown)
        }
        // 只枚举本进程的窗口，无需申请屏幕录制权限；保留系统合成的玻璃效果。
        let content = try await SCShareableContent.currentProcess
        guard let source = content.windows.first(where: { $0.windowID == CGWindowID(window.windowNumber) }) else {
            throw CocoaError(.fileWriteUnknown)
        }
        let filter = SCContentFilter(desktopIndependentWindow: source)
        let configuration = SCStreamConfiguration()
        configuration.width = Int(filter.contentRect.width * CGFloat(filter.pointPixelScale))
        configuration.height = Int(filter.contentRect.height * CGFloat(filter.pointPixelScale))
        configuration.showsCursor = false
        configuration.ignoreGlobalClipSingleWindow = true
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration)
        let rep = NSBitmapImageRep(cgImage: image)
        guard let data = rep.representation(using: .png, properties: [:]) else { throw CocoaError(.fileWriteUnknown) }
        try await Task.detached { try data.write(to: URL(fileURLWithPath: path)) }.value
    }
}

private struct VaultWindowRoot: View {
    let application: ApplicationWorkspace
    let record: WindowRecord
    let delegate: AppDelegate
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        ShellView()
            .environment(\.sidebarContrastOverride, M33aInspection.requestsIncreasedContrast)
            .environment(application)
            .environment(record.layout).environment(record.workspace)
            .frame(minWidth: 900, minHeight: 560)
            .background(WindowRegistration(application: application, record: record))
            .alert("Error", isPresented: Binding(get: { record.workspace.error != nil },
                                                set: { if !$0 { record.workspace.error = nil } })) {
                Button("OK") { record.workspace.error = nil }
            } message: { Text(record.workspace.error ?? "") }
            .task {
                let open = openWindow
                let openSettingsAction = openSettings
                application.showWindow = { id in open(id: "vault", value: id) }
                application.openSettingsHandler = { openSettingsAction() }
                let first = record === application.initial
                if first {
                    await application.start()
                    record.workspace.syncFocusDiagramMenu()
                    EditorCommandInspection.application = application
                    let workspace = record.workspace
                    let layout = record.layout
                    let args = ProcessInfo.processInfo.arguments
                    if args.contains("--reading-wait-for-scan") || args.contains("--search-wait-for-scan") {
                        while workspace.scanning { try? await Task.sleep(for: .milliseconds(10)) }
                    }
                    for arg in args where arg.hasPrefix("--note=") { workspace.openNote(String(arg.dropFirst("--note=".count))) }
                    if let arg = args.first(where: { $0.hasPrefix("--quick-open-query=") }) {
                        workspace.presentQuickOpen()
                        workspace.updateQuickOpen(query: String(arg.dropFirst("--quick-open-query=".count)), marked: false)
                    }
                    if let arg = args.first(where: { $0.hasPrefix("--search-query=") }) {
                        workspace.showSearchPanel()
                        workspace.updateSearch(query: String(arg.dropFirst("--search-query=".count)), marked: false)
                    }
                    if let arg = args.first(where: { $0.hasPrefix("--inspect-select-tool=") }) {
                        let raw = String(arg.dropFirst("--inspect-select-tool=".count))
                        if let tool = StaticTool(rawValue: raw) {
                            let id = ToolID.tool(tool)
                            if let region = layout.region(containing: id), let group = layout.group(containing: id) {
                                layout.visible[region] = true
                                layout.select(id, in: group.id)
                            }
                        }
                    }
                    if args.contains("--search-wait-for-scan") { await workspace.waitForSearchTasks() }
                    if args.contains("--inspect-hide-left") { layout.visible[.left] = false }
                    if let arg = args.first(where: { $0.hasPrefix("--inspect-left-width=") }), let width = Double(arg.dropFirst("--inspect-left-width=".count)) { layout.size[.left] = width }
                    delegate.ready = true
                    #if DEBUG
                    if let arg = args.first(where: { $0.hasPrefix("--settings-inspection=") }) {
                        await SettingsInspection.run(application: application, workspace: workspace,
                                                     output: String(arg.dropFirst("--settings-inspection=".count)))
                        return
                    }
                    #endif
                    if let arg = args.first(where: { $0.hasPrefix("--multi-window-inspection=") }) {
                        await MultiWindowInspection.baseline(workspace: workspace, output: String(arg.dropFirst("--multi-window-inspection=".count)))
                        return
                    }
                    if let arg = args.first(where: { $0.hasPrefix("--check-vault-lifecycle=") }) {
                        await WorkspaceInspection.checkLifecycle(workspace, output: String(arg.dropFirst("--check-vault-lifecycle=".count)))
                    }
                    delegate.inspectWhenReady()
                }
            }
    }
}
