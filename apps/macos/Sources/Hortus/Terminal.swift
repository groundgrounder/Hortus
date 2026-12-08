import AppKit
import Darwin
import SwiftTerm
import SwiftUI

/// 单个 PTY 的执行体：普通 shell 或一个 Agent。
///
/// SwiftTerm 拥有 PTY 和终端仿真；窗口级的标签控制器拥有多个实例。
/// 这个对象只负责一条会话的启动、终止与退出等待。
@Observable @MainActor
final class TerminalSession {
    enum Kind {
        case shell
        case agent
    }

    enum State: Equatable {
        case empty
        /// 库根已设置，视图挂载后启动 shell。
        /// 只有这个状态会自动启动 shell，自己退出的 shell 不因界面刷新被重新拉起。
        case starting
        /// Agent 模板已通过，等待视图挂载后 exec。
        case startingAgent
        case running
        case exited(Int32?)
        case failed
    }

    private(set) var state: State = .empty
    private(set) var root: String?
    private var view: HortusTerminalView?
    private var stopWaiters: [CheckedContinuation<Void, Never>] = []
    private var killTask: Task<Void, Never>?
    private(set) var nerdFonts: TerminalNerdFonts?
    /// 进程结束回调由标签控制器接管，用于记录 Agent 会话终态。
    var onTerminated: ((Int32?) -> Void)?
    var onFailedToStart: (() -> Void)?
    private var pendingAgent: AgentStart?
    /// 尚未就绪时排队；进程启动后按顺序补发，首次打开终端也不丢字。
    private var pendingSends: [PendingSend] = []
    #if DEBUG
    private(set) var inspectionFontReadyBeforeShell = false
    private(set) var inspectionSends: [InspectionSend] = []
    @ObservationIgnored var inspectionSink: ((String) -> Void)?
    var inspectionTabKind = "shell"
    #endif

    private struct PendingSend {
        let text: String
        let bracketedPaste: Bool
    }

    #if DEBUG
    struct InspectionSend {
        let text: String
        let bracketedPaste: Bool
        let tabKind: String
        let queued: Bool
    }
    #endif

    struct AgentStart {
        let executable: String
        let args: [String]
        let session: String
        /// 核心补强后的子进程 PATH；Finder 启动下也能找到 Homebrew 与工具链。
        let path: String
        /// 自定义命令模式写入缓存目录的只读指南文件路径；模板模式为空。
        let guideFile: String?
    }

    private let kind: Kind

    init(kind: Kind = .shell) {
        self.kind = kind
        let installed = TerminalNerdFonts.installed
        Task { [weak self] in
            let catalog = await installed.value
            guard let self else { return }
            self.nerdFonts = catalog
            self.view?.glyphFallbackProvider = catalog.provider
            self.startIfPossible()
        }
    }

    var statusText: String {
        switch state {
        case .empty: return L10n.string("Open a folder to use the terminal")
        case .starting, .startingAgent, .running: return ""
        case .exited: return L10n.string("Process exited")
        case .failed: return L10n.string("Unable to start the terminal")
        }
    }

    var isRunning: Bool {
        if case .running = state { return view?.process.running == true }
        return false
    }

    /// 运行中或正在启动的会话都能接收；启动阶段的载荷先排队。
    var acceptsSend: Bool {
        switch state {
        case .running, .starting, .startingAgent: true
        case .empty, .exited, .failed: false
        }
    }

    /// 发送用户文本，不追加任何回车。未就绪时排队，进入运行后补发一次。
    @discardableResult
    func sendText(_ text: String, bracketedPaste: Bool = false) -> Bool {
        guard !text.isEmpty else { return false }
        let payload = PendingSend(text: text, bracketedPaste: bracketedPaste)
        switch state {
        case .starting, .startingAgent:
            pendingSends.append(payload)
            return true
        case .running:
            if deliver(payload, queued: false) { return true }
            pendingSends.append(payload)
            return true
        case .empty, .exited, .failed:
            return false
        }
    }

    private func deliver(_ pending: PendingSend, queued: Bool) -> Bool {
        let text = TerminalPayload.sanitized(pending.text, allowLayout: pending.bracketedPaste)
        guard !text.isEmpty else { return true }
        let payload = PendingSend(text: text, bracketedPaste: pending.bracketedPaste)
        var bytes = Array(text.utf8)
        if payload.bracketedPaste {
            bytes = Array("\u{1b}[200~".utf8) + bytes + Array("\u{1b}[201~".utf8)
        }
        #if DEBUG
        if let sink = inspectionSink {
            sink(String(decoding: bytes, as: UTF8.self))
            record(payload, queued: queued)
            return true
        }
        #endif
        guard state == .running, let view, view.process.running else { return false }
        view.send(bytes)
        #if DEBUG
        record(payload, queued: queued)
        #endif
        return true
    }

    private func flushPendingSends() {
        guard state == .running, !pendingSends.isEmpty else { return }
        let sends = pendingSends
        pendingSends.removeAll()
        for payload in sends where !deliver(payload, queued: true) {
            pendingSends.append(payload)
        }
    }

    #if DEBUG
    private func record(_ payload: PendingSend, queued: Bool) {
        inspectionSends.append(InspectionSend(text: payload.text, bracketedPaste: payload.bracketedPaste,
                                              tabKind: inspectionTabKind, queued: queued))
        if inspectionSends.count > 8 { inspectionSends.removeFirst(inspectionSends.count - 8) }
    }

    var inspectionPendingSendCount: Int { pendingSends.count }

    /// 单元测试模拟进程就绪；补发路径与真实启动回调相同。
    func inspectionMarkRunning() {
        state = .running
        flushPendingSends()
    }
    #endif

    func attach(_ view: HortusTerminalView, fontSize: Double, terminalFont: String?) {
        self.view = view
        view.processDelegate = view.delegateProxy
        view.applyAppearance(fontSize: fontSize, terminalFont: terminalFont)
        view.glyphFallbackProvider = nerdFonts?.provider
        startIfPossible()
        startPendingAgent()
    }

    /// 状态和 Restart 覆盖层只用于已经退出或失败的 shell。
    var showsStatusOverlay: Bool {
        switch state {
        case .exited, .failed: true
        case .empty, .starting, .startingAgent, .running: false
        }
    }

    func detach(_ view: HortusTerminalView) {
        // SwiftUI 移动面板时复用同一个 PTY 视图，不能在这里结束进程。
        guard self.view === view else { return }
    }

    func update(fontSize: Double, terminalFont: String?) {
        view?.applyAppearance(fontSize: fontSize, terminalFont: terminalFont)
    }

    func focus() {
        guard let view, let window = view.window else { return }
        window.makeFirstResponder(view)
        UndoMenuState.scheduleRefresh()
    }

    func clearScreen() {
        guard let view, view.process.running else { return }
        view.send([12])
    }

    func makeView(fontSize: Double, terminalFont: String?) -> HortusTerminalView {
        if let view {
            view.removeFromSuperview()
            attach(view, fontSize: fontSize, terminalFont: terminalFont)
            return view
        }
        let view = HortusTerminalView(session: self)
        attach(view, fontSize: fontSize, terminalFont: terminalFont)
        return view
    }

    func setRoot(_ root: String?) {
        Task { @MainActor [weak self] in await self?.setRootAndWait(root) }
    }

    /// 新窗口没有旧 PTY 需要等待；在第一次关闭可能插入前设置根目录。
    func setInitialRoot(_ root: String) {
        guard self.root == nil, state == .empty else { return }
        self.root = root
        state = .starting
        startIfPossible()
    }

    func setRootAndWait(_ root: String?) async {
        // 再次打开同一个库保留正在运行的 shell。
        if self.root == root, state == .running { return }
        if self.root != root {
            pendingSends.removeAll()
            await stopAndWait()
        }
        self.root = root
        state = root == nil ? .empty : .starting
        startIfPossible()
    }

    func restart() {
        guard kind == .shell, root != nil else { return }
        switch state {
        case .exited, .failed: break
        default: return
        }
        guard let view, !view.process.running, !view.process.windingDown else { return }
        pendingSends.removeAll()
        state = .starting
        startIfPossible()
    }

    /// Agent 的 exec 在模板校验和快照完成后才开始；视图尚未挂载时排队。
    @discardableResult
    func startAgent(executable: String, args: [String], session: String, path: String,
                    guideFile: String? = nil) -> Bool {
        guard root != nil else { return false }
        pendingAgent = AgentStart(executable: executable, args: args, session: session,
                                  path: path, guideFile: guideFile)
        state = .startingAgent
        startPendingAgent()
        return true
    }

    func stopAndWait() async {
        pendingAgent = nil
        pendingSends.removeAll()
        if state == .startingAgent {
            state = .empty
            return
        }
        guard let view, view.process.running || view.process.windingDown else {
            killTask?.cancel()
            return
        }
        await withCheckedContinuation { continuation in
            stopWaiters.append(continuation)
            sendTerminationSignals(for: view)
        }
    }

    /// 在 AppKit 进入 terminateLater 的嵌套循环前开始关闭。
    /// 那里不能依赖 MainActor 任务或 SwiftTerm 的主队列退出监视。
    func stopForShutdown(completion: @escaping @Sendable () -> Void) {
        killTask?.cancel()
        killTask = nil
        pendingAgent = nil
        pendingSends.removeAll()
        guard let pid = view?.process.shellPid, pid > 0 else {
            state = .empty
            completion()
            return
        }
        Self.signalProcessGroup(pid, signal: SIGHUP)
        DispatchQueue.global(qos: .userInitiated).async {
            let deadline = ProcessInfo.processInfo.systemUptime + 1
            while !Self.hasExited(pid), ProcessInfo.processInfo.systemUptime < deadline {
                Thread.sleep(forTimeInterval: 0.01)
            }
            if !Self.hasExited(pid) { Self.signalProcessGroup(pid, signal: SIGKILL) }
            while !Self.hasExited(pid) { Thread.sleep(forTimeInterval: 0.01) }
            completion()
        }
    }

    nonisolated private static func hasExited(_ pid: pid_t) -> Bool {
        var info = siginfo_t()
        // kill(pid, 0) 对僵尸进程也成功；WNOWAIT 把状态留给 SwiftTerm 的主队列监视。
        let result = waitid(P_PID, id_t(pid), &info, WEXITED | WNOHANG | WNOWAIT)
        return result == 0 ? info.si_pid == pid : errno == ECHILD
    }

    private func startIfPossible() {
        guard kind == .shell, nerdFonts != nil, state == .starting, let root, let view,
              !view.process.running, !view.process.windingDown else { return }
        let shell = ProcessInfo.processInfo.environment["SHELL"].flatMap { $0.isEmpty ? nil : $0 } ?? "/bin/zsh"
        var environment = ProcessInfo.processInfo.environment
        environment["TERM"] = "xterm-256color"
        environment["HORTUS_VAULT"] = root
        environment["PATH"] = Self.appendingBundledHelpers(to: environment["PATH"])
        // 普通 shell 不是 Agent 会话，不能继承可能残留的会话标识。
        environment.removeValue(forKey: "HORTUS_AGENT_SESSION")
        environment.removeValue(forKey: "HORTUS_AGENT_GUIDE_FILE")
        // 从 Finder 或程序坞启动时没有 locale；缺省会把中文文件名和输出当成 ASCII。
        if ["LANG", "LC_ALL", "LC_CTYPE"].allSatisfy({ environment[$0]?.isEmpty ?? true }) {
            environment["LANG"] = Self.utf8Locale()
        }
        let variables = environment.map { "\($0.key)=\($0.value)" }.sorted()
        #if DEBUG
        inspectionFontReadyBeforeShell = view.glyphFallbackProvider === nerdFonts?.provider
        #endif
        state = .running
        view.startProcess(executable: shell, args: ["-l"], environment: variables, currentDirectory: root)
        flushPendingSends()
    }

    private func startPendingAgent() {
        guard state == .startingAgent, let pending = pendingAgent, let root, let view,
              !view.process.running, !view.process.windingDown else { return }
        var environment = ProcessInfo.processInfo.environment
        environment["TERM"] = "xterm-256color"
        environment["HORTUS_VAULT"] = root
        environment["HORTUS_AGENT_SESSION"] = pending.session
        environment["PATH"] = Self.appendingBundledHelpers(to: pending.path)
        if let guideFile = pending.guideFile, !guideFile.isEmpty {
            environment["HORTUS_AGENT_GUIDE_FILE"] = guideFile
        } else {
            environment.removeValue(forKey: "HORTUS_AGENT_GUIDE_FILE")
        }
        if ["LANG", "LC_ALL", "LC_CTYPE"].allSatisfy({ environment[$0]?.isEmpty ?? true }) {
            environment["LANG"] = Self.utf8Locale()
        }
        let variables = environment.map { "\($0.key)=\($0.value)" }.sorted()
        state = .running
        pendingAgent = nil
        view.startProcess(executable: pending.executable, args: pending.args,
                          environment: variables, currentDirectory: root)
        flushPendingSends()
    }

    /// 若应用包内存在 `Contents/Helpers/hortus`，将 `Contents/Helpers` 追加到 PATH 尾部（去重、不抢占用户前置路径）。
    nonisolated static func appendingBundledHelpers(
        to path: String?,
        bundleURL: URL = Bundle.main.bundleURL
    ) -> String {
        let existing = (path ?? "").split(separator: ":", omittingEmptySubsequences: true).map(String.init)
        let helper = CLIHelper.bundledCLIURL(bundleURL: bundleURL)
        guard FileManager.default.fileExists(atPath: helper.path) else {
            return existing.joined(separator: ":")
        }
        let helpersDir = CLIHelper.bundledHelpersDirectory(bundleURL: bundleURL).standardizedFileURL.path
        if existing.contains(helpersDir) {
            return existing.joined(separator: ":")
        }
        return (existing + [helpersDir]).joined(separator: ":")
    }

    private func sendTerminationSignals(for view: HortusTerminalView) {
        let pid = view.process.shellPid
        guard pid > 0 else {
            view.terminate()
            return
        }
        killTask?.cancel()
        Self.signalProcessGroup(pid, signal: SIGHUP)
        killTask = Task { [weak self, weak view] in
            do { try await Task.sleep(for: .seconds(1)) } catch { return }
            guard let self, let view else { return }
            if view.process.running || view.process.windingDown {
                Self.signalProcessGroup(pid, signal: SIGKILL)
                view.terminate()
            }
            // SwiftUI 移除视图后 SwiftTerm 可能不再回调；停止等待必须显式完成。
            self.processTerminated(exitCode: nil)
        }
    }

    private func processTerminated(exitCode: Int32?) {
        killTask?.cancel()
        killTask = nil
        state = root == nil ? .empty : .exited(exitCode)
        let waiters = stopWaiters
        stopWaiters.removeAll()
        waiters.forEach { $0.resume() }
        onTerminated?(exitCode)
    }

    private func processFailed() {
        killTask?.cancel()
        killTask = nil
        state = .failed
        let waiters = stopWaiters
        stopWaiters.removeAll()
        waiters.forEach { $0.resume() }
        onFailedToStart?()
    }

    /// 第一个已安装、符合用户语言顺序的 UTF-8 locale；形式与 Terminal.app 相同，例如 zh_CN.UTF-8。
    nonisolated static func utf8Locale(preferred: [String] = Locale.preferredLanguages,
                                       region: String? = Locale.current.region?.identifier,
                                       installed: (String) -> Bool = {
                                           FileManager.default.fileExists(atPath: "/usr/share/locale/\($0)")
                                       }) -> String {
        for identifier in preferred {
            let language = Locale.Language(identifier: identifier)
            guard let code = language.languageCode?.identifier else { continue }
            let script = language.script?.identifier
            var regions = [language.region?.identifier, region].compactMap { $0 }
            if code == "zh" { regions.append(script == "Hant" ? "TW" : "CN") }
            for candidate in regions.map({ "\(code)_\($0).UTF-8" }) where installed(candidate) {
                return candidate
            }
        }
        return "en_US.UTF-8"
    }

    fileprivate func didTerminate(exitCode: Int32?) { processTerminated(exitCode: exitCode) }
    fileprivate func didFailToStart() { processFailed() }

    nonisolated private static func signalProcessGroup(_ pid: pid_t, signal: Int32) {
        // forkpty 在 macOS 上为子进程建立会话；先发进程组，避免 shell 启动的程序变成孤儿。
        _ = kill(-pid, signal)
        _ = kill(pid, signal)
    }
}

// Used only by inspections that run behind explicit check arguments.
extension TerminalSession {
    var inspectionShellPid: pid_t { view?.process.running == true ? view?.process.shellPid ?? 0 : 0 }
    var inspectionView: HortusTerminalView? { view }
    var inspectionViewAttached: Bool { view?.window != nil }
    func inspectionSend(_ text: String) {
        view?.send(Array(text.utf8))
    }
}

@MainActor
final class HortusTerminalView: LocalProcessTerminalView {
    let delegateProxy: DelegateProxy

    init(frame: CGRect = .zero, session: TerminalSession) {
        delegateProxy = DelegateProxy(session: session)
        super.init(frame: frame)
        processDelegate = delegateProxy
        applyNativeColors()
        caretViewTracksFocus = true
        cursorBlinkResetsOnInput = true
        suspendsRenderingWhenNotVisible = true
        translatesAutoresizingMaskIntoConstraints = false
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    func applyAppearance(fontSize: Double, terminalFont: String?) {
        let resolved = TerminalFonts.font(family: terminalFont, size: CGFloat(fontSize))
        if font.fontName != resolved.fontName || font.pointSize != resolved.pointSize {
            font = resolved
        }
        applyNativeColors()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyNativeColors()
    }

    private func applyNativeColors() {
        // SwiftTerm 在 AppKit 绘制之外换算前景色；用本视图的外观解析。
        // 背景必须是面板的真实颜色：SwiftTerm 用它回答 OSC 11、反显并从它派生 256 色。
        // `.clear` 是零 alpha 的黑色，曾让程序看到黑色终端。只保留 alpha 让玻璃透出。
        effectiveAppearance.performAsCurrentDrawingAppearance {
            nativeForegroundColor = NSColor.labelColor.usingColorSpace(.sRGB) ?? .labelColor
            nativeBackgroundColor = NSColor.textBackgroundColor.usingColorSpace(.sRGB) ?? .textBackgroundColor
        }
        backgroundOpacity = 0
    }

    final class DelegateProxy: NSObject, LocalProcessTerminalViewDelegate {
        weak var session: TerminalSession?

        init(session: TerminalSession) { self.session = session }

        func sizeChanged(source: LocalProcessTerminalView, newCols: Int, newRows: Int) { }
        func setTerminalTitle(source: LocalProcessTerminalView, title: String) { }
        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) { }
        func processTerminated(source: TerminalView, exitCode: Int32?) {
            session?.didTerminate(exitCode: exitCode)
        }
        func processFailedToStart(source: TerminalView, error: LocalProcessError) {
            session?.didFailToStart()
        }
    }
}

private struct TerminalRepresentable: NSViewRepresentable {
    let session: TerminalSession
    let fontSize: Double
    let terminalFont: String?

    func makeNSView(context: Context) -> HortusTerminalView {
        return session.makeView(fontSize: fontSize, terminalFont: terminalFont)
    }

    func updateNSView(_ nsView: HortusTerminalView, context: Context) {
        session.update(fontSize: fontSize, terminalFont: terminalFont)
        session.attach(nsView, fontSize: fontSize, terminalFont: terminalFont)
    }

    static func dismantleNSView(_ nsView: HortusTerminalView, coordinator: ()) {
        // 会话由窗口控制器拥有并在库或窗口关闭时停止；重绘不能杀掉进程。
    }
}

struct TerminalPanel: View {
    @Environment(Workspace.self) private var workspace
    let tab: TerminalTab
    let fontSize: Double

    var body: some View {
        ZStack {
            TerminalRepresentable(session: tab.session, fontSize: fontSize, terminalFont: workspace.terminalFont)
                .id(tab.id)
                .clipShape(.rect(cornerRadius: 12, style: .continuous))
            statusOverlay
        }
        .padding(8)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(tab.title)
    }

    @ViewBuilder private var statusOverlay: some View {
        switch tab.kind {
        case .shell:
            if tab.session.showsStatusOverlay {
                VStack(spacing: 10) {
                    Text(tab.session.statusText).font(.callout).foregroundStyle(.secondary)
                    Button(L10n.string("Restart")) { tab.session.restart() }
                        .buttonStyle(.borderedProminent)
                }
                .padding(18)
                .glassEffect(.regular, in: .rect(cornerRadius: 14, style: .continuous))
            }
        case .agent:
            switch tab.agentPhase {
            case .preparing:
                VStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(L10n.string("Preparing snapshot…")).font(.callout).foregroundStyle(.secondary)
                }
                .padding(18)
                .glassEffect(.regular, in: .rect(cornerRadius: 14, style: .continuous))
            case .failed(let message):
                VStack(spacing: 8) {
                    Text(L10n.string("Agent failed to start")).font(.callout.weight(.medium))
                    Text(message).font(.caption).foregroundStyle(.secondary)
                        .multilineTextAlignment(.center).frame(maxWidth: 420)
                    Button(L10n.string("Restart Agent")) { workspace.terminals.restart(tab) }
                        .buttonStyle(.borderedProminent)
                }
                .padding(18)
                .glassEffect(.regular, in: .rect(cornerRadius: 14, style: .continuous))
            case .exited:
                VStack(spacing: 8) {
                    Text(L10n.string("Agent exited")).font(.callout).foregroundStyle(.secondary)
                    Button(L10n.string("Restart Agent")) { workspace.terminals.restart(tab) }
                        .buttonStyle(.borderedProminent)
                }
                .padding(18)
                .glassEffect(.regular, in: .rect(cornerRadius: 14, style: .continuous))
            case .idle, .running:
                EmptyView()
            }
        }
    }
}
