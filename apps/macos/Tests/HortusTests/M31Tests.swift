import AppKit
import Foundation
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M31Tests {
    @Test func policyResolveMatrixCoversInteractiveBackgroundForegroundAndOverrides() {
        // 1. 正常交互启动（空参数、单文件路径、文件夹参数）→ .interactive
        let interactiveCases: [[String]] = [
            [],
            ["Hortus"],
            ["Hortus", "/tmp/note.md"],
            ["Hortus", "--folder=/tmp/vault"],
            ["Hortus", "--vault=/tmp/vault"],
            ["Hortus", "--dark"],
        ]
        for args in interactiveCases {
            #expect(
                InspectionWindowPolicy.resolve(arguments: args, environment: [:], isTestHost: false) == .interactive,
                "正常启动参数 \(args) 必须解析为 .interactive"
            )
        }
        #expect(InspectionWindowPolicy.activationPolicy(for: .interactive) == .regular)
        #expect(InspectionWindowPolicy.activationPolicy(for: .foreground) == .regular)
        #expect(InspectionWindowPolicy.activationPolicy(for: .background) == .accessory)

        // 2. 单元测试宿主检测默认 → .background
        #expect(InspectionWindowPolicy.resolve(arguments: ["Hortus"], environment: [:], isTestHost: true) == .background)
        #expect(InspectionWindowPolicy.resolve(
            arguments: ["Hortus"],
            environment: ["HORTUS_TEST_BACKGROUND": "1"]
        ) == .background)
        #expect(InspectionWindowPolicy.resolve(
            arguments: ["Hortus"],
            environment: ["XCTestConfigurationFilePath": "/tmp/Hortus.xctestconfiguration"]
        ) == .background)
        #expect(InspectionWindowPolicy.resolve(
            arguments: ["/usr/bin/swiftpm-testing-helper", "--test-bundle-path", "/tmp/Hortus.xctest"],
            environment: [:]
        ) == .background)

        // 3. 截屏与非硬件 CGEvent 自检默认 → .background
        var backgroundFlags = [
            "--snapshot=/tmp/out.png",
            "--about-snapshot=/tmp/about.png",
            "--metrics=/tmp/metrics.json",
            "--search-performance=/tmp/search.json",
            "--reading-inspection=/tmp/reading.json",
            "--edit-inspection=/tmp/edit.json",
            "--diagram-inspection=/tmp/diagram.json",
            "--diagram-scroll-stability=/tmp/stability.json",
            "--toolbar-inspection=/tmp/toolbar.json",
            "--terminal-inspection=/tmp/terminal.json",
            "--terminal-idle=/tmp/terminal-idle.json",
            "--multi-window-inspection=/tmp/multi.json",
            "--check-vault-lifecycle=/tmp/lifecycle.json",
            "--editor-command-inspection=/tmp/commands.json",
        ]
        #if DEBUG
        backgroundFlags += [
            "--agent-inspection=m30-demo-snapshots",
            "--agent-launch-inspection=/tmp/agent.json",
            "--settings-inspection=/tmp/settings.json",
            "--tool-tabs-inspection=/tmp/tool-tabs.json",
            "--tool-label-inspection=/tmp/tool-label.json",
            "--file-ops-inspection=/tmp/file-ops.json",
            "--embeds-inspection=/tmp/embeds.json",
            "--knowledge-ui-inspection=/tmp/knowledge.json",
            "--diagram-focus-inspection=/tmp/focus.json",
            "--terminal-font-inspection=/tmp/font.json",
            "--send-to-terminal-inspection=/tmp/send.json",
        ]
        #endif
        for flag in backgroundFlags {
            #expect(
                InspectionWindowPolicy.resolve(arguments: ["Hortus", flag], environment: [:], isTestHost: false) == .background,
                "自动化自检参数 \(flag) 应默认解析为 .background"
            )
        }

        // 4. 显式前台覆写优先级高于自动后台判断
        #expect(InspectionWindowPolicy.resolve(
            arguments: ["Hortus", "--snapshot=/tmp/out.png", "--inspect-foreground"],
            environment: [:],
            isTestHost: false
        ) == .foreground)
        #expect(InspectionWindowPolicy.resolve(
            arguments: ["Hortus", "--reading-inspection=/tmp/r.json"],
            environment: ["HORTUS_INSPECT_FOREGROUND": "1"],
            isTestHost: false
        ) == .foreground)

        // 5. 真实 CGEvent / 全屏悬停模式默认 → .foreground；显式后台覆写可强制 → .background
        var foregroundFlags = [
            "--inspect-fullscreen",
            "--inspect-fullscreen-top",
        ]
        #if DEBUG
        foregroundFlags += [
            "--multi-window-tab-drag",
            "--tool-drag-inspection=/tmp/tool-drag.json",
        ]
        #endif
        for flag in foregroundFlags {
            #expect(
                InspectionWindowPolicy.resolve(arguments: ["Hortus", flag], environment: [:], isTestHost: false) == .foreground,
                "前台硬件事件自检参数 \(flag) 应默认解析为 .foreground"
            )
            #expect(
                InspectionWindowPolicy.resolve(
                    arguments: ["Hortus", flag, "--inspect-background"],
                    environment: [:],
                    isTestHost: false
                ) == .background
            )
            #expect(
                InspectionWindowPolicy.resolve(
                    arguments: ["Hortus", flag],
                    environment: ["HORTUS_INSPECT_BACKGROUND": "1"],
                    isTestHost: false
                ) == .background
            )
        }

        // 6. 显式后台覆写可作用于普通启动参数
        #expect(InspectionWindowPolicy.resolve(
            arguments: ["Hortus", "--inspect-background"],
            environment: [:],
            isTestHost: false
        ) == .background)
        #expect(InspectionWindowPolicy.resolve(
            arguments: ["Hortus"],
            environment: ["HORTUS_INSPECT_BACKGROUND": "1"],
            isTestHost: false
        ) == .background)
    }

    @Test func sidebarVisualEffectViewPreservesActiveMaterialInBackgroundModeOnly() throws {
        TestWindowSupport.ensureBackgroundHost()

        // 1. 纯策略函数验证
        #expect(SidebarVisualEffectView.defaultState(for: .interactive) == .followsWindowActiveState)
        #expect(SidebarVisualEffectView.defaultState(for: .foreground) == .followsWindowActiveState)
        #expect(SidebarVisualEffectView.defaultState(for: .background) == .active)

        func firstVisualEffectView(in view: NSView) -> NSVisualEffectView? {
            if let effect = view as? NSVisualEffectView { return effect }
            for subview in view.subviews {
                if let found = firstVisualEffectView(in: subview) { return found }
            }
            return nil
        }

        defer { InspectionWindowPolicy.modeOverrideForTesting = nil }

        // 2. .interactive 模式：保持 Finder 原生 .followsWindowActiveState
        InspectionWindowPolicy.modeOverrideForTesting = .interactive
        let interactiveRepresentable = SidebarVisualEffectView()
        #expect(interactiveRepresentable.state == .followsWindowActiveState)
        let interactiveEffect = NSVisualEffectView()
        SidebarVisualEffectView.configure(interactiveEffect)
        #expect(interactiveEffect.state == .followsWindowActiveState)
        let interactiveHost = NSHostingView(rootView: EdgeSidebarBackdrop(region: .left, dark: false, increasedContrast: false))
        interactiveHost.frame = NSRect(x: 0, y: 0, width: 260, height: 500)
        interactiveHost.layoutSubtreeIfNeeded()
        #expect(try #require(firstVisualEffectView(in: interactiveHost)).state == .followsWindowActiveState)

        // 3. .background 模式：默认解析为 .active 防止无焦点后台截屏失活退灰
        InspectionWindowPolicy.modeOverrideForTesting = .background
        let backgroundRepresentable = SidebarVisualEffectView()
        #expect(backgroundRepresentable.state == .active)
        let backgroundEffect = NSVisualEffectView()
        SidebarVisualEffectView.configure(backgroundEffect)
        #expect(backgroundEffect.state == .active)
        let backgroundHost = NSHostingView(rootView: EdgeSidebarBackdrop(region: .right, dark: true, increasedContrast: false))
        backgroundHost.frame = NSRect(x: 0, y: 0, width: 260, height: 500)
        backgroundHost.layoutSubtreeIfNeeded()
        #expect(try #require(firstVisualEffectView(in: backgroundHost)).state == .active)
    }

    @Test func testSourceStaticGuardForbidsDirectWindowRaisingAndAppActivation() throws {
        let testsDirectory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let fileURLs = try FileManager.default.contentsOfDirectory(
            at: testsDirectory,
            includingPropertiesForKeys: nil
        )
        .filter { $0.pathExtension == "swift" }
        .sorted { $0.lastPathComponent < $1.lastPathComponent }

        #expect(fileURLs.count >= 40, "测试目录应包含全部既有测试文件")

        let forbiddenPatterns: [(label: String, token: String)] = [
            ("order-front-regardless", ["orderFront", "Regardless("].joined()),
            ("make-key-and-order-front", ["makeKeyAnd", "OrderFront("].joined()),
            ("order-front", [".order", "Front("].joined()),
            ("app-activate", ["NSApp", ".activate"].joined()),
            ("shared-app-activate", ["NSApplication.shared", ".activate"].joined()),
        ]
        let allowedM26SpySignature = "override func " + ["makeKeyAnd", "OrderFront("].joined() + "_ sender: Any?) {"

        var violations: [String] = []
        for url in fileURLs {
            let fileName = url.lastPathComponent
            if fileName == "TestWindowSupport.swift" { continue }
            let source = try String(contentsOf: url, encoding: .utf8)
            for (index, rawLine) in source.components(separatedBy: .newlines).enumerated() {
                let trimmed = rawLine.trimmingCharacters(in: .whitespaces)
                if trimmed.hasPrefix("//") { continue }
                if fileName == "M26Tests.swift", trimmed == allowedM26SpySignature {
                    continue
                }
                for (label, token) in forbiddenPatterns where rawLine.contains(token) {
                    violations.append("\(fileName):\(index + 1): forbidden \(label)")
                }
            }
        }

        #expect(violations.isEmpty, "检测到禁止的测试抢屏/激活调用:\n\(violations.joined(separator: "\n"))")
    }

    @Test func testHostStaysNonRegularInactiveAndOrdersWindowsBehindUserApps() {
        TestWindowSupport.ensureBackgroundHost()
        #expect(InspectionWindowPolicy.current == .background)
        #expect(NSApp.activationPolicy() != .regular)
        #expect(!NSApp.isActive)

        let window = NonIntrusiveTestWindow(
            contentRect: NSRect(x: 40, y: 40, width: 420, height: 300),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        TestWindowSupport.present(window)
        defer { window.close() }

        #expect(window.isVisible)
        #expect(window.level == TestWindowSupport.backgroundWindowLevel)
        #expect(window.level.rawValue < NSWindow.Level.normal.rawValue)
        #expect(!NSApp.isActive)

        // 后台态补全浮窗相对父窗排序，绝不越过普通前台应用层级
        let popup = NSPanel(
            contentRect: NSRect(x: 60, y: 60, width: 220, height: 120),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        popup.isReleasedWhenClosed = false
        InspectionWindowPolicy.orderPopup(popup, relativeTo: window)
        defer {
            window.removeChildWindow(popup)
            popup.orderOut(nil)
            popup.close()
        }

        #expect(popup.isVisible)
        #expect(popup.parent === window)
        #expect(popup.level == window.level)
        #expect(!NSApp.isActive)
    }
}
