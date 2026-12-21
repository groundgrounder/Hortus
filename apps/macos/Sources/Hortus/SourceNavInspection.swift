#if DEBUG
import AppKit
import Foundation
import HortusCore

/// NAV-SRC-01 后台 Retina 视觉取证（严格仅在 DEBUG 自检包编译，Release 包零侵入）：
/// 1) 阅读态与编辑态行号跳转高亮效果；
/// 2) 设置页 General「外部编辑器」分组在浅色与深色下的布局与文案观感。
@MainActor
enum SourceNavInspection {
    nonisolated static let argument = "--source-nav-inspection="

    private static func wait(seconds: Double = 20, _ condition: () -> Bool) async throws {
        let deadline = ProcessInfo.processInfo.systemUptime + seconds
        while !condition() {
            guard ProcessInfo.processInfo.systemUptime < deadline else {
                throw CocoaError(.fileReadUnknown)
            }
            try await Task.sleep(for: .milliseconds(25))
        }
    }

    private static func settingsMenuItem(in menu: NSMenu) -> NSMenuItem? {
        for item in menu.items {
            if item.keyEquivalent == ",", item.keyEquivalentModifierMask.contains(.command), !item.isSeparatorItem {
                return item
            }
            if let submenu = item.submenu, let found = settingsMenuItem(in: submenu) {
                return found
            }
        }
        return nil
    }

    private static func settingsWindow(excluding existing: Set<ObjectIdentifier>) -> NSWindow? {
        NSApp.windows.first {
            $0.isVisible && $0.styleMask.contains(.titled)
                && !existing.contains(ObjectIdentifier($0)) && !($0.delegate is VaultWindowController)
        }
    }

    private static func openSettingsWindow(
        application: ApplicationWorkspace,
        excluding existing: Set<ObjectIdentifier>
    ) async throws -> NSWindow {
        application.openSettingsHandler?()
        try await Task.sleep(for: .milliseconds(300))
        if settingsWindow(excluding: existing) == nil {
            _ = NSApp.sendAction(Selector(("showSettingsWindow:")), to: nil, from: nil)
            try await Task.sleep(for: .milliseconds(350))
        }
        if settingsWindow(excluding: existing) == nil,
           let item = NSApp.mainMenu.flatMap(settingsMenuItem(in:)), let action = item.action {
            NSApp.sendAction(action, to: item.target, from: item)
        }
        try await wait { settingsWindow(excluding: existing) != nil }
        let window = settingsWindow(excluding: existing)!
        InspectionWindowPolicy.present(window)
        return window
    }

    private static func scrollSettingsFormToBottom(in window: NSWindow) {
        func findScrollViews(_ view: NSView) -> [NSScrollView] {
            var list: [NSScrollView] = []
            if let sv = view as? NSScrollView { list.append(sv) }
            for sub in view.subviews { list.append(contentsOf: findScrollViews(sub)) }
            return list
        }
        guard let root = window.contentView else { return }
        for sv in findScrollViews(root) {
            if let doc = sv.documentView {
                let maxY = max(0, doc.bounds.height - sv.contentView.bounds.height)
                sv.contentView.scroll(to: CGPoint(x: 0, y: maxY))
                sv.reflectScrolledClipView(sv.contentView)
            }
        }
    }

    static func run(
        application: ApplicationWorkspace,
        record: WindowRecord,
        outputDirectory: URL
    ) async {
        do {
            try FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)
            let workspace = record.workspace
            try await wait { workspace.root != nil && application.ready && record.window != nil }
            guard let window = record.window else { throw CocoaError(.featureUnsupported) }

            let frame = window.frame
            window.setFrame(NSRect(x: frame.minX, y: frame.maxY - 760, width: 1220, height: 760), display: true)
            InspectionWindowPolicy.present(window)

            // 打开目标文档并在阅读态跳转到 L22-L24 展示短时高亮
            workspace.openNote("Target.md")
            try await wait { workspace.current?.path == "Target.md" && workspace.current?.loading == false }
            guard let doc = workspace.current?.document else { throw CocoaError(.fileReadUnknown) }
            doc.reading = true
            try await wait { doc.mountedTextView?.isReading == true && doc.mountedTextView?.readingCoordinator?.model != nil }

            let lightAppearance = NSAppearance(named: .aqua)
            NSApp.appearance = lightAppearance
            window.appearance = lightAppearance
            NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
            try await Task.sleep(for: .milliseconds(250))

            workspace.openNoteAtLine(path: "Target.md", reveal: SourceLineReveal(startLine: 22, endLine: 24))
            try await Task.sleep(for: .milliseconds(220))
            let readingHighlightVisible = doc.mountedTextView?.lineHighlightVisible ?? false
            let readingDirty = doc.dirty
            try await AppDelegate.snapshot(
                to: outputDirectory.appendingPathComponent("01-reading-line-highlight-light.png").path,
                window: window
            )

            // 切到编辑态并跳转到 L22-L24 展示编辑态高亮效果（深色）
            let darkAppearance = NSAppearance(named: .darkAqua)
            NSApp.appearance = darkAppearance
            window.appearance = darkAppearance
            doc.reading = false
            try await wait { doc.mountedTextView?.isReading == false }
            InspectionWindowPolicy.present(window)
            window.layoutIfNeeded()
            window.displayIfNeeded()
            NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
            try await Task.sleep(for: .milliseconds(450))
            workspace.openNoteAtLine(path: "Target.md", reveal: SourceLineReveal(startLine: 22, endLine: 24))
            window.layoutIfNeeded()
            window.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(260))
            let editingHighlightVisible = doc.mountedTextView?.lineHighlightVisible ?? false
            let editingDirty = doc.dirty
            try await AppDelegate.snapshot(
                to: outputDirectory.appendingPathComponent("02-editing-line-highlight-dark.png").path,
                window: window
            )

            // 打开设置页 General，展示「外部编辑器」分组（浅色 + 深色）
            let existing = Set(NSApp.windows.map { ObjectIdentifier($0) })
            let settingsWindow = try await openSettingsWindow(application: application, excluding: existing)
            try await wait { SettingsInspectionBridge.current != nil && SettingsInspectionBridge.current?.loading == false }
            let model = SettingsInspectionBridge.current!
            model.tab = .general
            model.selectExternalEditorPreset("vscode")
            try await Task.sleep(for: .milliseconds(350))

            NSApp.appearance = lightAppearance
            settingsWindow.appearance = lightAppearance
            scrollSettingsFormToBottom(in: settingsWindow)
            NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: settingsWindow)
            try await Task.sleep(for: .milliseconds(280))
            try await AppDelegate.snapshot(
                to: outputDirectory.appendingPathComponent("03-settings-external-editor-light.png").path,
                window: settingsWindow
            )

            NSApp.appearance = darkAppearance
            settingsWindow.appearance = darkAppearance
            scrollSettingsFormToBottom(in: settingsWindow)
            NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: settingsWindow)
            try await Task.sleep(for: .milliseconds(280))
            try await AppDelegate.snapshot(
                to: outputDirectory.appendingPathComponent("04-settings-external-editor-dark.png").path,
                window: settingsWindow
            )

            let summary: [String: Any] = [
                "reading_highlight_visible": readingHighlightVisible,
                "reading_dirty": readingDirty,
                "editing_highlight_visible": editingHighlightVisible,
                "editing_dirty": editingDirty,
                "external_editor_preset": model.externalEditorPreset,
                "external_editor_command": model.externalEditorCommand,
                "external_editor_args": model.externalEditorArgs,
            ]
            let data = try JSONSerialization.data(withJSONObject: summary, options: [.prettyPrinted, .sortedKeys])
            try data.write(to: outputDirectory.appendingPathComponent("summary.json"))
            NSApp.terminate(nil)
        } catch {
            fputs("SourceNavInspection failed: \(error)\n", stderr)
            exit(1)
        }
    }
}
#endif
