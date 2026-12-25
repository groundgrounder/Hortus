import Foundation
import SwiftUI

enum TerminalTabKind: Equatable {
    case shell
}

@Observable @MainActor
final class TerminalTab: Identifiable {
    let id: UUID
    let kind: TerminalTabKind = .shell
    let session: TerminalSession
    var title: String

    init(id: UUID = UUID(), title: String) {
        self.id = id
        self.title = title
        session = TerminalSession()
    }
}

/// 每个窗口唯一的终端会话控制器：只按稳定 UUID 持有纯粹 Shell 会话和进程。
/// 工具标签的顺序与选中状态在 `Layout`，这里不再保存第二份标签真相。
@Observable @MainActor
final class TerminalController {
    private(set) var tabs: [UUID: TerminalTab] = [:]
    private(set) var creationOrder: [UUID] = []
    weak var workspace: Workspace?
    private(set) var root: String?
    private var fontSize = 15.0
    private var terminalFont: String?
    private var shellCount = 0
    @ObservationIgnored private var focusTask: Task<Void, Never>?

    func tab(_ id: UUID) -> TerminalTab? { tabs[id] }

    /// 当前终端由布局的选中状态决定；静态工具选中时回落到最后使用的终端。
    var current: TerminalTab? {
        guard let id = workspace?.layout?.currentTerminalID else { return nil }
        return tabs[id]
    }

    var currentSession: TerminalSession? { current?.session }

    var allTabs: [TerminalTab] { creationOrder.compactMap { tabs[$0] } }

    var activeForegroundTaskCount: Int {
        tabs.values.count { $0.session.hasForegroundTask }
    }

    func hasForegroundTask(for id: UUID) -> Bool {
        tabs[id]?.session.hasForegroundTask == true
    }

    /// 发送目标：优先当前活跃且运行中的 Shell，其次最后一个运行中；
    /// 仍在启动的标签排在后面，由会话队列补发。
    func targetSessionForSend() -> TerminalTab? {
        if let current, current.session.isRunning { return current }
        if let running = allTabs.last(where: { $0.session.isRunning }) { return running }
        if let current, current.session.acceptsSend { return current }
        return allTabs.last { $0.session.acceptsSend }
    }

    var shellTabs: [TerminalTab] { allTabs }

    // MARK: 库与窗口的建立和关闭

    /// 换库或关闭库：覆盖该窗口全部会话，其它窗口不受影响。
    /// 终端工具本身由 `Workspace` 在根目录确定后重建。
    func setRootAndWait(_ newRoot: String?) async {
        if root == newRoot, !tabs.isEmpty { return }
        await stopAll()
        root = newRoot
        shellCount = 0
    }

    /// 新窗口在第一次关闭可能插入前建立根目录；会话在布局工具就位后创建。
    func setInitialRoot(_ newRoot: String) {
        guard root == nil else { return }
        root = newRoot
    }

    func update(fontSize: Double, terminalFont: String?) {
        self.fontSize = fontSize
        self.terminalFont = terminalFont
        for tab in tabs.values { tab.session.update(fontSize: fontSize, terminalFont: terminalFont) }
    }

    /// 退出流程只回收已有 Shell 进程组。
    func stopForShutdown(completion: @escaping @Sendable () -> Void) {
        let group = DispatchGroup()
        for tab in tabs.values {
            group.enter()
            tab.session.stopForShutdown { group.leave() }
        }
        if tabs.isEmpty { completion(); return }
        group.notify(queue: .global(qos: .userInitiated)) { @Sendable in completion() }
    }

    private func stopAll() async {
        let previous = allTabs
        tabs.removeAll()
        creationOrder.removeAll()
        for tab in previous {
            await tab.session.stopAndWait()
        }
    }

    // MARK: 会话创建与关闭

    @discardableResult
    func createShell() -> TerminalTab? {
        guard let root else { return nil }
        let tab = makeTab(title: nextShellTitle())
        tab.session.setInitialRoot(root)
        return tab
    }

    /// 恢复或迁移时按布局里的 UUID 建立普通 Shell，不新造标签。
    @discardableResult
    func adopt(id: UUID, root: String) -> TerminalTab? {
        guard self.root == root else { return nil }
        if let existing = tabs[id] { return existing }
        let tab = TerminalTab(id: id, title: nextShellTitle())
        configure(tab)
        tab.session.setInitialRoot(root)
        tabs[id] = tab
        creationOrder.append(id)
        return tab
    }

    private func makeTab(title: String) -> TerminalTab {
        let tab = TerminalTab(title: title)
        configure(tab)
        tabs[tab.id] = tab
        creationOrder.append(tab.id)
        return tab
    }

    /// 停掉布局里已经不存在的会话；由窗口在布局变化后调用。
    func trim(to keep: Set<UUID>) async {
        for id in creationOrder where !keep.contains(id) {
            await stopAndRemove(id)
        }
    }

    // MARK: 命令

    @discardableResult
    func newShellTab() -> TerminalTab? {
        guard let workspace else { return nil }
        return workspace.addShell(to: workspace.layout?.defaultTerminalGroupID)
    }

    func select(_ tab: TerminalTab) {
        guard tabs[tab.id] === tab else { return }
        workspace?.layout?.reveal(.terminal(tab.id))
        focusSoon()
    }

    func close(_ tab: TerminalTab) async {
        guard tabs[tab.id] === tab else { return }
        if let workspace {
            await workspace.closeTerminal(tab.id)
        } else {
            await stopAndRemove(tab.id)
        }
    }

    /// 只终止指定实例的进程组；布局项由调用方移除。
    func stopAndRemove(_ id: UUID) async {
        guard let tab = tabs[id] else { return }
        tabs.removeValue(forKey: id)
        creationOrder.removeAll { $0 == id }
        await tab.session.stopAndWait()
    }

    func focus() {
        guard let view = currentSession?.attachedView, let window = view.window else { return }
        window.makeFirstResponder(view)
        UndoMenuState.scheduleRefresh()
    }

    func clearScreen() {
        currentSession?.clearScreen()
    }

    func focusSoon() {
        focusTask?.cancel()
        let targetID = current?.id
        focusTask = Task { @MainActor [weak self] in
            defer { self?.focusTask = nil }
            do { try await Task.sleep(for: .milliseconds(20)) } catch { return }
            guard !Task.isCancelled, let self, self.current?.id == targetID else { return }
            self.focus()
        }
    }

    /// 面板刚从收起重开时视图晚于命令挂载；每窗仅保留单一可取消聚焦请求并复核目标标签未变。
    func focusWhenReady(_ tab: TerminalTab? = nil) {
        focusTask?.cancel()
        let targetID = (tab ?? current)?.id
        focusTask = Task { @MainActor [weak self] in
            defer { self?.focusTask = nil }
            for _ in 0..<120 {
                guard !Task.isCancelled, let self else { return }
                let target = tab ?? self.current
                guard self.current?.id == targetID else { return }
                if let view = target?.session.attachedView, let window = view.window,
                   window.makeFirstResponder(view) {
                    UndoMenuState.scheduleRefresh()
                    return
                }
                do { try await Task.sleep(for: .milliseconds(10)) } catch { return }
            }
        }
    }

    private func configure(_ tab: TerminalTab) {
        tab.session.update(fontSize: fontSize, terminalFont: terminalFont)
        #if DEBUG
        tab.session.inspectionTabKind = "shell"
        #endif
    }

    private func nextShellTitle() -> String {
        shellCount += 1
        return shellCount == 1 ? L10n.string("Shell") : "\(L10n.string("Shell")) \(shellCount)"
    }
}

#if DEBUG
extension TerminalController {
    /// 自检读取真实标签状态；生产可执行文件不包含这些字段。
    func inspectionTabStates() -> [[String: Any]] {
        var ordered: [TerminalTab] = []
        if let layout = workspace?.layout {
            for id in layout.terminalIDs {
                if let tab = tabs[id] { ordered.append(tab) }
            }
        }
        for tab in allTabs where !ordered.contains(where: { $0.id == tab.id }) { ordered.append(tab) }
        return ordered.enumerated().map { index, tab in
            let selected = workspace?.layout?.groups.values.flatMap { $0 }.contains {
                $0.selected == .terminal(tab.id)
            } ?? false
            return [
                "index": index,
                "id": tab.id.uuidString,
                "kind": "shell",
                "title": tab.title,
                "selected": selected,
                "pid": Int(tab.session.activeShellPid),
                "session_state": String(describing: tab.session.state),
            ]
        }
    }
}
#endif
