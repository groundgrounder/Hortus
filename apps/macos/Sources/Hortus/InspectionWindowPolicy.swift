import AppKit
import Foundation
import SwiftUI

/// 应用窗口呈现与激活策略：正常用户交互、后台无干扰自动化、显式前台自检。
enum InspectionWindowMode: Equatable, Sendable {
    case interactive
    case background
    case foreground
}

/// 统一管理 macOS 窗口呈现、应用激活与后台材质保活策略的单一真源。
///
/// - `.interactive`：正常用户交互启动，保持 `.regular` 激活策略、正常前抬激活与系统活跃态材质。
/// - `.background`：单元测试宿主及自动化截屏/非硬件事件自检默认启用，收敛至 `.accessory`、
///   低层级 `orderBack(nil)` 与活跃侧栏材质，绝不调用 `NSApp.activate(...)` 或抢占前台焦点。
/// - `.foreground`：显式 `--inspect-foreground` / `HORTUS_INSPECT_FOREGROUND=1` 或确需真实前台
///   WindowServer / 硬件 `CGEvent` 坐标的自检入口。
enum InspectionWindowPolicy {
    /// 低于普通窗口层级（0）且高于桌面壁纸，即使 SwiftUI 内部建窗前抬也不会越过用户当前前台窗口。
    nonisolated static let backgroundWindowLevel = NSWindow.Level(rawValue: NSWindow.Level.normal.rawValue - 1)

    /// 仅供单元测试覆写当前模式以验证交互/后台分支契约；生产运行始终为 `nil`。
    @MainActor static var modeOverrideForTesting: InspectionWindowMode?
    /// 仅供单元测试在模拟 `.interactive` 路由验证时抑制真实 `NSApp.activate(...)` 抢焦。
    @MainActor static var suppressAppActivationForTesting = false

    @MainActor static var current: InspectionWindowMode {
        if let override = modeOverrideForTesting {
            return override
        }
        return resolve()
    }

    @MainActor static var isBackground: Bool {
        current == .background
    }

    private nonisolated static func isTruthy(_ raw: String?) -> Bool {
        guard let raw else { return false }
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "1", "true", "yes", "on":
            return true
        default:
            return false
        }
    }

    nonisolated static func isCurrentProcessTestHost(
        arguments: [String] = ProcessInfo.processInfo.arguments,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Bool {
        if isTruthy(environment["HORTUS_TEST_BACKGROUND"]) {
            return true
        }
        if let config = environment["XCTestConfigurationFilePath"], !config.isEmpty {
            return true
        }
        if let executable = arguments.first, !executable.hasPrefix("-") {
            let name = URL(fileURLWithPath: executable).lastPathComponent
            if name.contains("swiftpm-testing-helper")
                || name.hasSuffix("xctest")
                || name.contains("HortusPackageTests") {
                return true
            }
        }
        return false
    }

    /// 纯函数模式解析，供应用启动与单测矩阵共用。
    nonisolated static func resolve(
        arguments: [String] = ProcessInfo.processInfo.arguments,
        environment: [String: String] = ProcessInfo.processInfo.environment,
        isTestHost: Bool? = nil
    ) -> InspectionWindowMode {
        // 1. 显式命令行开关（若同时传入，以最后出现者为准）
        let lastForegroundArg = arguments.lastIndex(of: "--inspect-foreground")
        let lastBackgroundArg = arguments.lastIndex(of: "--inspect-background")
        if let fg = lastForegroundArg, let bg = lastBackgroundArg {
            return fg > bg ? .foreground : .background
        }
        if lastForegroundArg != nil { return .foreground }
        if lastBackgroundArg != nil { return .background }

        // 2. 显式环境变量覆写
        if isTruthy(environment["HORTUS_INSPECT_FOREGROUND"]) { return .foreground }
        if isTruthy(environment["HORTUS_INSPECT_BACKGROUND"]) { return .background }

        // 3. 单元测试宿主默认后台无干扰
        let resolvedTestHost = isTestHost ?? isCurrentProcessTestHost(arguments: arguments, environment: environment)
        if resolvedTestHost {
            return .background
        }

        // 4. 确需真实前台 WindowServer / 硬件 CGEvent 坐标的自检入口
        if requiresForegroundInspection(arguments) {
            return .foreground
        }

        // 5. 自动化截屏与非硬件事件自检默认进入后台无干扰态
        if hasBackgroundInspectionArgument(arguments) {
            return .background
        }

        return .interactive
    }

    private nonisolated static func requiresForegroundInspection(_ arguments: [String]) -> Bool {
        if arguments.contains(where: { $0 == "--inspect-fullscreen" || $0 == "--inspect-fullscreen-top" }) {
            return true
        }
        #if DEBUG
        if arguments.contains(where: { $0 == "--multi-window-tab-drag" || $0.hasPrefix("--tool-drag-inspection=") }) {
            return true
        }
        #endif
        return false
    }

    private nonisolated static func hasBackgroundInspectionArgument(_ arguments: [String]) -> Bool {
        if arguments.contains(where: { arg in
            arg.hasPrefix("--snapshot=")
                || arg.hasPrefix("--about-snapshot=")
                || arg.hasPrefix("--metrics=")
                || arg.hasPrefix("--search-performance=")
                || arg.hasPrefix("--reading-inspection=")
                || arg.hasPrefix("--edit-inspection=")
                || arg.hasPrefix("--diagram-inspection=")
                || arg.hasPrefix("--diagram-scroll-stability=")
                || arg.hasPrefix("--toolbar-inspection=")
                || arg.hasPrefix("--terminal-inspection=")
                || arg.hasPrefix("--terminal-idle=")
                || arg.hasPrefix("--multi-window-inspection=")
                || arg.hasPrefix("--check-vault-lifecycle=")
                || arg.hasPrefix("--editor-command-inspection=")
        }) {
            return true
        }
        #if DEBUG
        if arguments.contains(where: { arg in
            arg.hasPrefix("--agent-")
                || arg.hasPrefix("--settings-inspection=")
                || arg.hasPrefix("--tool-tabs-inspection=")
                || arg.hasPrefix("--tool-label-inspection=")
                || arg.hasPrefix("--file-ops-inspection=")
                || arg.hasPrefix("--embeds-inspection=")
                || arg.hasPrefix("--knowledge-ui-inspection=")
                || arg.hasPrefix("--diagram-focus-inspection=")
                || arg.hasPrefix("--terminal-font-inspection=")
                || arg.hasPrefix("--send-to-terminal-inspection=")
        }) {
            return true
        }
        #endif
        return false
    }

    nonisolated static func activationPolicy(for mode: InspectionWindowMode) -> NSApplication.ActivationPolicy {
        switch mode {
        case .interactive, .foreground:
            return .regular
        case .background:
            return .accessory
        }
    }

    nonisolated static func sidebarEffectState(for mode: InspectionWindowMode) -> NSVisualEffectView.State {
        switch mode {
        case .interactive, .foreground:
            return .followsWindowActiveState
        case .background:
            return .active
        }
    }

    /// 供 `SidebarVisualEffectView` 使用的默认材质状态：
    /// 后台自检/截屏进程中保活为 `.active`；正常交互与常规单测（未显式覆写且非截屏自检）保持 `.followsWindowActiveState`。
    @MainActor static var defaultSidebarEffectState: NSVisualEffectView.State {
        if let override = modeOverrideForTesting {
            return sidebarEffectState(for: override)
        }
        let nonTestMode = resolve(isTestHost: false)
        return sidebarEffectState(for: nonTestMode)
    }

    @MainActor static func configureApplication(_ app: NSApplication = .shared) {
        let policy = activationPolicy(for: current)
        if app.activationPolicy() != policy {
            app.setActivationPolicy(policy)
        }
    }

    /// 在窗口首次挂载或即将呈现时配置后台防抢屏属性（防切 Spaces、低层级、后台压底）。
    @MainActor static func prepareWindow(_ window: NSWindow?) {
        guard let window, isBackground else { return }
        configureBackgroundWindow(window)
    }

    @MainActor static func present(_ window: NSWindow?, ignoringOtherApps: Bool = false) {
        switch current {
        case .interactive, .foreground:
            window?.makeKeyAndOrderFront(nil)
            activateAppIfNeeded(ignoringOtherApps: ignoringOtherApps)
        case .background:
            guard let window else { return }
            configureBackgroundWindow(window)
            window.orderBack(nil)
        }
    }

    @MainActor static func activateAppIfNeeded(ignoringOtherApps: Bool = false) {
        guard current != .background, !suppressAppActivationForTesting else { return }
        if ignoringOtherApps {
            NSApp?.activate(ignoringOtherApps: true)
        } else {
            NSApp?.activate()
        }
    }

    @MainActor static func makeKeyIfAllowed(_ window: NSWindow?) {
        switch current {
        case .interactive, .foreground:
            window?.makeKey()
        case .background:
            guard let window else { return }
            configureBackgroundWindow(window)
            window.orderBack(nil)
        }
    }

    /// 补全浮窗层级控制：后台模式下挂靠父窗层级上方，绝不越过其他前台应用。
    @MainActor static func orderPopup(_ popup: NSWindow, relativeTo parent: NSWindow) {
        if popup.parent == nil {
            parent.addChildWindow(popup, ordered: .above)
        }
        if isBackground {
            if popup.level != parent.level {
                popup.level = parent.level
            }
            popup.order(.above, relativeTo: parent.windowNumber)
        } else {
            popup.orderFront(nil)
        }
    }

    @MainActor private static func configureBackgroundWindow(_ window: NSWindow) {
        if window.level != backgroundWindowLevel {
            window.level = backgroundWindowLevel
        }
        var behavior = window.collectionBehavior
        behavior.insert(.ignoresCycle)
        behavior.remove(.moveToActiveSpace)
        if window.collectionBehavior != behavior {
            window.collectionBehavior = behavior
        }
        if window.hidesOnDeactivate {
            window.hidesOnDeactivate = false
        }
        if window.isVisible {
            window.orderBack(nil)
        }
    }
}

/// 挂载到 SwiftUI 窗口场景的轻量探针：在窗口首次上屏前同步套用后台防抢屏层级。
struct InspectionWindowProbe: NSViewRepresentable {
    func makeNSView(context: Context) -> ProbeView { ProbeView() }
    func updateNSView(_ view: ProbeView, context: Context) { view.applyIfNeeded() }

    final class ProbeView: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            applyIfNeeded()
        }

        func applyIfNeeded() {
            InspectionWindowPolicy.prepareWindow(window)
        }
    }
}
