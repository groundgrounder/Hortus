#if DEBUG
import AppKit
import SwiftUI

@MainActor
enum M33bInspection {
    nonisolated static let argument = "--split-inspection="

    static var requestsIncreasedContrast: Bool {
        let arguments = ProcessInfo.processInfo.arguments
        return arguments.contains { $0.hasPrefix(argument) } && arguments.contains("--split-style=contrast")
    }

    static func run(record: WindowRecord, outputDirectory: URL, arguments: [String]) async throws {
        guard InspectionWindowPolicy.isBackground, let window = record.window,
              let splitController = (window.windowController as? VaultWindowController)?.splitController
                  ?? (window.contentViewController as? VaultSplitViewController),
              let noteSplit = splitController.noteSplitController,
              let toolbarController = splitController.toolbarController else {
            throw CocoaError(.featureUnsupported)
        }
        try FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)

        let workspace = record.workspace
        let layout = record.layout
        let application = workspace.application

        // 确保样本笔记存在且已加载完成
        let sampleNotes = ["Alpha.md", "Beta.md", "Gamma.md", "Delta.md", "Epsilon.md", "Zeta.md",
                           "Eta.md", "Theta.md", "Iota.md", "Kappa.md", "Lambda.md", "Mu.md",
                           "Nu.md", "Xi.md", "Diagram.mmd"]
        let availableNotes = sampleNotes.filter { workspace.entries[$0] != nil }
        guard availableNotes.count >= 4 else { throw CocoaError(.fileNoSuchFile) }

        func openAll(_ paths: [String]) async throws {
            for path in paths where !workspace.tabs.contains(where: { $0.path == path }) {
                workspace.openNote(path)
            }
            for _ in 0..<150 where workspace.tabs.contains(where: \.loading) {
                try await Task.sleep(for: .milliseconds(20))
            }
        }

        func resetToSingle(_ paths: [String]) async throws {
            workspace.closeAllTabs()
            for _ in 0..<100 where !workspace.tabs.isEmpty || workspace.preparingClose {
                try await Task.sleep(for: .milliseconds(15))
            }
            try await openAll(paths)
            if let first = paths.first {
                workspace.openNote(first)
            }
        }

        func configureWindow(
            width: CGFloat,
            height: CGFloat = 780,
            leftVisible: Bool = true,
            rightVisible: Bool = true,
            leftWidth: CGFloat = 260,
            rightWidth: CGFloat = 260,
            dark: Bool,
            increasedContrast: Bool = false,
            labels: Bool = false,
            active: Bool = true
        ) async throws {
            let appearance = NSAppearance(
                named: increasedContrast
                    ? (dark ? .accessibilityHighContrastDarkAqua : .accessibilityHighContrastAqua)
                    : (dark ? .darkAqua : .aqua)
            )
            NSApp.appearance = appearance
            window.appearance = appearance
            toolbarController.systemContrast = { increasedContrast }
            toolbarController.refreshContrast()
            application?.showToolbarLabels = labels
            application?.syncAllWindowToolbars()
            let frame = window.frame
            window.setFrame(NSRect(x: frame.minX, y: frame.maxY - height, width: width, height: height), display: true)
            InspectionWindowPolicy.present(window)
            layout.visible[.left] = leftVisible
            layout.visible[.right] = rightVisible
            layout.size = [.left: leftWidth, .right: rightWidth]
            try await settle(window)
            NotificationCenter.default.post(
                name: active ? NSWindow.didBecomeKeyNotification : NSWindow.didResignKeyNotification,
                object: window
            )
            try await settle(window, delayMs: 260)
        }

        var scenarioSummaries: [[String: Any]] = []

        func captureScenario(
            _ name: String,
            scrollDelta: CGFloat = 0,
            active: Bool = true,
            extra: [String: Any] = [:]
        ) async throws -> [String: Any] {
            if scrollDelta > 0 {
                _ = scrollNoteViewsDown(in: window, delta: scrollDelta)
                try await settle(window, delayMs: 260)
            }
            // 在布局稳定之后、截屏之前模拟窗口活跃/失焦通知，避免期间异步 synchronize 将后台窗重置为失焦态。
            NotificationCenter.default.post(
                name: active ? NSWindow.didBecomeKeyNotification : NSWindow.didResignKeyNotification,
                object: window
            )
            try await Task.sleep(for: .milliseconds(140))
            let pngURL = outputDirectory.appendingPathComponent("\(name).png")
            let jsonURL = outputDirectory.appendingPathComponent("\(name).json")
            try await AppDelegate.snapshot(to: pngURL.path, window: window)
            var metrics = measureMultiPane(window: window, workspace: workspace, layout: layout, noteSplit: noteSplit)
            metrics["scenario"] = name
            for (k, v) in extra { metrics[k] = v }
            let data = try JSONSerialization.data(withJSONObject: metrics, options: [.prettyPrinted, .sortedKeys])
            try data.write(to: jsonURL)
            scenarioSummaries.append(metrics)
            return metrics
        }

        // Scenario 1: 浅色 2 栏分栏（栏 1 焦点，滚动后呈现柔边顶栏模糊与焦点圆点）
        try await configureWindow(width: 1380, leftWidth: 250, rightWidth: 250, dark: false)
        try await resetToSingle(["Alpha.md", "Beta.md", "Gamma.md"])
        _ = workspace.splitTabRight("Gamma.md")
        workspace.focusPane(workspace.panes[0].id, selecting: "Alpha.md")
        try await settle(window)
        _ = try await captureScenario("01-two-pane-light", scrollDelta: 120)

        // Scenario 2: 深色 2 栏分栏（切换焦点至栏 2，对比焦点圆点与非焦点弱化）
        try await configureWindow(width: 1380, leftWidth: 250, rightWidth: 250, dark: true)
        workspace.focusPane(workspace.panes[1].id, selecting: "Gamma.md")
        try await settle(window)
        _ = try await captureScenario("02-two-pane-dark", scrollDelta: 120)

        // Scenario 3: 宽窗 3 栏分栏（含 .mmd 图表笔记与 Markdown 笔记并排）
        try await configureWindow(width: 1480, leftWidth: 230, rightWidth: 230, dark: true)
        try await resetToSingle(["Alpha.md", "Beta.md", "Gamma.md", "Delta.md"])
        _ = workspace.splitTabRight("Beta.md")
        _ = workspace.splitTabRight("Gamma.md")
        workspace.focusPane(workspace.panes[1].id)
        try await settle(window)
        _ = try await captureScenario("03-three-pane-wide", scrollDelta: 80)

        // Scenario 4: 窄窗/折叠侧栏 2 栏，每栏多标签触发 >= 56 pt 与独立 ▾ 溢出下拉菜单
        try await configureWindow(width: 920, leftVisible: false, rightVisible: false, dark: true)
        let overflowPool = Array(availableNotes.filter { $0.hasSuffix(".md") }.prefix(14))
        try await resetToSingle(overflowPool)
        if overflowPool.count >= 12 {
            let splitIndex = overflowPool.count / 2
            _ = workspace.splitTabRight(overflowPool[splitIndex])
            for path in overflowPool.dropFirst(splitIndex + 1) {
                _ = workspace.moveTab(path, toPane: workspace.panes[1].id)
            }
            workspace.focusPane(workspace.panes[0].id, selecting: overflowPool[0])
        }
        try await settle(window)
        let overflowPickers = findTabPickers(in: window)
        var pickerInfo: [[String: Any]] = []
        for picker in overflowPickers {
            let menu = picker.tabMenu()
            pickerInfo.append([
                "pane_id": picker.paneID?.uuidString ?? "",
                "item_count": menu.items.count,
                "titles": menu.items.map(\.title),
                "selected": menu.items.filter { $0.state == .on }.map(\.title),
            ])
        }
        _ = try await captureScenario("04-two-pane-narrow-overflow", extra: ["overflow_pickers": pickerInfo])
        if let firstPicker = overflowPickers.first {
            let menuURL = outputDirectory.appendingPathComponent("04-two-pane-narrow-overflow.menu.png")
            try await snapshotPickerMenu(firstPicker.tabMenu(), button: firstPicker, window: window, path: menuURL.path)
        }

        // Scenario 5: 图标与文字模式（.iconAndLabel）2 栏零重叠对齐
        try await configureWindow(width: 1380, leftVisible: true, rightVisible: true, leftWidth: 260, rightWidth: 260, dark: true, labels: true)
        try await resetToSingle(["Alpha.md", "Beta.md", "Gamma.md"])
        _ = workspace.splitTabRight("Gamma.md")
        workspace.focusPane(workspace.panes[0].id, selecting: "Alpha.md")
        try await settle(window)
        _ = try await captureScenario("05-two-pane-labels")

        // Scenario 6: 焦点从栏 1（阅读）切换至栏 2（编辑），且两栏均编辑时仅焦点栏显示底部格式栏 + 大纲/反链/查找/Agent 联动
        try await configureWindow(width: 1380, leftVisible: true, rightVisible: true, leftWidth: 240, rightWidth: 280, dark: true, labels: false)
        layout.reveal(.tool(.outline))
        try await resetToSingle(["Alpha.md", "Beta.md"])
        _ = workspace.splitTabRight("Beta.md")
        workspace.focusPane(workspace.panes[0].id, selecting: "Alpha.md")
        if let docA = workspace.tabs.first(where: { $0.path == "Alpha.md" })?.document { docA.reading = true }
        if let docB = workspace.tabs.first(where: { $0.path == "Beta.md" })?.document { docB.reading = false }
        try await settle(window)
        let beforeFocus = try await captureScenario("06-focus-pane1-reading", extra: [
            "focused_note": workspace.selected ?? "",
            "agent_context_note": workspace.selected ?? "",
            "outline_headings": workspace.current?.document?.headings.map(\.title) ?? [],
            "find_target_path": EditorFind.targetTextView(in: workspace)?.representedPath ?? "",
        ])

        // 两栏都置为编辑态并把焦点切到栏 2，验证底部格式栏唯一（仅栏 2 显示）且顶栏/大纲/查找/Agent 全跟随栏 2
        if let docA = workspace.tabs.first(where: { $0.path == "Alpha.md" })?.document { docA.reading = false }
        workspace.focusPane(workspace.panes[1].id, selecting: "Beta.md")
        try await settle(window)
        let afterFocus = try await captureScenario("06-focus-pane2-editing", extra: [
            "focused_note": workspace.selected ?? "",
            "agent_context_note": workspace.selected ?? "",
            "outline_headings": workspace.current?.document?.headings.map(\.title) ?? [],
            "find_target_path": EditorFind.targetTextView(in: workspace)?.representedPath ?? "",
            "both_panes_editing": workspace.tabs.compactMap(\.document).allSatisfy { !$0.reading },
            "before_focused_note": beforeFocus["focused_note"] ?? "",
        ])
        let focusSummaryData = try JSONSerialization.data(
            withJSONObject: ["before": beforeFocus, "after": afterFocus],
            options: [.prettyPrinted, .sortedKeys]
        )
        try focusSummaryData.write(to: outputDirectory.appendingPathComponent("06-focus-routing.json"))

        // 切回阅读态方便后续场景干净采集
        for tab in workspace.tabs { tab.document?.reading = true }

        // Scenario 7: 增强对比度 2 栏
        try await configureWindow(width: 1380, leftWidth: 250, rightWidth: 250, dark: true, increasedContrast: true)
        workspace.focusPane(workspace.panes[0].id, selecting: "Alpha.md")
        try await settle(window)
        _ = try await captureScenario("07-two-pane-high-contrast")

        // Scenario 8: 失焦窗口 2 栏（验证焦点圆点、双栏玻璃轨与原生钮统一变暗）
        try await configureWindow(width: 1380, leftWidth: 250, rightWidth: 250, dark: true, increasedContrast: false, active: false)
        try await settle(window)
        _ = try await captureScenario("08-two-pane-inactive", active: false)

        // Scenario 9: 单栏无回归对照（零焦点圆点）
        try await configureWindow(width: 1380, leftWidth: 260, rightWidth: 260, dark: true, increasedContrast: false, active: true)
        try await resetToSingle(["Alpha.md", "Beta.md"])
        workspace.openNote("Alpha.md")
        try await settle(window)
        _ = try await captureScenario("09-single-pane-baseline")

        let summary: [String: Any] = [
            "operating_system": ProcessInfo.processInfo.operatingSystemVersionString,
            "scenarios": scenarioSummaries,
        ]
        try JSONSerialization.data(withJSONObject: summary, options: [.prettyPrinted, .sortedKeys])
            .write(to: outputDirectory.appendingPathComponent("summary.json"))
    }

    static func measureMultiPane(
        window: NSWindow,
        workspace: Workspace,
        layout: Layout,
        noteSplit: NoteSplitViewController
    ) -> [String: Any] {
        func descendants(_ view: NSView) -> [NSView] {
            [view] + view.subviews.flatMap(descendants)
        }
        func geometry(_ view: NSView) -> NSRect {
            let frame = view.convert(view.bounds, to: nil)
            guard let host = view.window else { return frame }
            return host === window ? frame : window.convertFromScreen(host.convertToScreen(frame))
        }
        func rectDict(_ r: NSRect) -> [String: CGFloat] {
            ["x": r.minX, "y": r.minY, "width": r.width, "height": r.height]
        }

        var metrics = M33aInspection.measure(window, layout: layout)
        let themeViews = (window.contentView?.superview ?? window.contentView).map(descendants) ?? []
        let contentViews = window.contentView.map(descendants) ?? []
        let toolbarViews = (window.toolbar?.visibleItems ?? []).compactMap(\.view).flatMap(descendants)

        let paneGeoms = noteSplit.paneGeometriesInWindow()
        let paneDicts: [[String: Any]] = paneGeoms.map { geom in
            let pane = workspace.pane(id: geom.paneID)
            return [
                "pane_id": geom.paneID.uuidString,
                "focused": geom.paneID == workspace.focusedPaneID,
                "selected": pane?.selected ?? "",
                "tab_count": pane?.tabPaths.count ?? 0,
                "frame": rectDict(geom.frameInWindow),
            ]
        }

        let sourceRect = (metrics["items"] as? [String: [String: Any]])?["source-mode"]?["container"] as? [String: CGFloat]
        let readEditRect = (metrics["items"] as? [String: [String: Any]])?["read-edit-toggle"]?["container"] as? [String: CGFloat]
        let sourceMaxX = sourceRect.map { ($0["x"] ?? 0) + ($0["width"] ?? 0) }
        let readEditMinX = readEditRect?["x"]

        var railEntries: [[String: Any]] = []
        var crossesSeam = false
        var overlapsSource = false
        var overlapsReadEdit = false

        for geom in paneGeoms {
            let probeID = "editor-pane-rail-" + geom.paneID.uuidString
            if let railView = toolbarViews.first(where: { $0.identifier?.rawValue == probeID }) {
                let r = geometry(railView)
                let insidePane = r.minX >= geom.frameInWindow.minX - 0.5 && r.maxX <= geom.frameInWindow.maxX + 0.5
                if !insidePane { crossesSeam = true }
                if let sourceMaxX, r.minX < sourceMaxX - 0.5 { overlapsSource = true }
                if let readEditMinX, r.maxX > readEditMinX + 0.5 { overlapsReadEdit = true }
                railEntries.append([
                    "pane_id": geom.paneID.uuidString,
                    "frame": rectDict(r),
                    "inside_pane": insidePane,
                ])
            }
        }

        let tabButtons = toolbarViews.compactMap { $0 as? TabDragButton.Button }
        let focusDotCount = tabButtons.filter(\.isShowingFocusDot).count
        let tabSlotWidths = toolbarViews
            .filter { $0.identifier?.rawValue.hasPrefix("editor-tab-slot-") == true }
            .map { geometry($0).width }
        let formatToolbars = contentViews.filter {
            $0.identifier?.rawValue.hasPrefix("format-toolbar-pane-") == true && !$0.isHiddenOrHasHiddenAncestor
        }

        metrics["pane_count"] = workspace.panes.count
        metrics["focused_pane_id"] = workspace.focusedPaneID.uuidString
        metrics["panes"] = paneDicts
        metrics["pane_rails"] = railEntries
        metrics["crosses_seam"] = crossesSeam
        metrics["overlaps_source_mode"] = overlapsSource
        metrics["overlaps_read_edit"] = overlapsReadEdit
        metrics["focus_dot_count"] = focusDotCount
        metrics["min_tab_slot_width"] = tabSlotWidths.min() ?? 0
        metrics["format_toolbar_count"] = formatToolbars.count
        metrics["toolbar_active"] = (window.toolbar?.delegate as? ShellToolbarController)?.activityState.isActive
        metrics["hosting_sizing_all_empty"] = noteSplit.hostingSizingOptions.allSatisfy { $0.isEmpty }
        metrics["tab_picker_count"] = toolbarViews.compactMap { $0 as? EditorTabPickerButton }.count
        _ = themeViews
        return metrics
    }

    private static func findTabPickers(in window: NSWindow) -> [EditorTabPickerButton] {
        func descendants(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(descendants) }
        return (window.toolbar?.visibleItems ?? [])
            .compactMap(\.view)
            .flatMap(descendants)
            .compactMap { $0 as? EditorTabPickerButton }
    }

    private static func snapshotPickerMenu(
        _ menu: NSMenu,
        button: EditorTabPickerButton,
        window: NSWindow,
        path: String
    ) async throws {
        let show: @MainActor @Sendable () -> Void = { button.present(menu) }
        let timeout = Timer(timeInterval: 4, target: menu, selector: #selector(NSMenu.cancelTracking),
                            userInfo: nil, repeats: false)
        RunLoop.main.add(timeout, forMode: .eventTracking)
        defer { timeout.invalidate(); menu.cancelTracking() }
        RunLoop.main.perform(inModes: [.default]) { MainActor.assumeIsolated { show() } }
        try await Task.sleep(for: .milliseconds(350))
        guard NSApp.windows.contains(where: {
            $0.isVisible && String(describing: type(of: $0)).localizedCaseInsensitiveContains("menu")
        }) else { throw CocoaError(.fileReadUnknown) }
        try await AppDelegate.snapshotDisplay(to: path, around: window)
    }

    private static func scrollNoteViewsDown(in window: NSWindow, delta: CGFloat) -> Int {
        guard let contentView = window.contentView else { return 0 }
        var scrolled = 0
        func visit(_ view: NSView) {
            if let scroll = view as? DiagramScrollView, let document = scroll.documentView {
                let clip = scroll.contentView
                let topInset = scroll.contentInsets.top
                let maxTravel = max(0, document.frame.height + topInset + scroll.contentInsets.bottom - clip.bounds.height)
                if maxTravel > 1 {
                    let travel = min(delta, maxTravel)
                    let targetY = document.isFlipped ? (-topInset + travel) : max(0, document.frame.height - clip.bounds.height + topInset - travel)
                    clip.scroll(to: NSPoint(x: -scroll.contentInsets.left, y: targetY))
                    scroll.reflectScrolledClipView(clip)
                    scrolled += 1
                }
            }
            for child in view.subviews { visit(child) }
        }
        visit(contentView)
        return scrolled
    }

    private static func settle(_ window: NSWindow, delayMs: UInt64 = 420) async throws {
        window.layoutIfNeeded()
        window.displayIfNeeded()
        try await Task.sleep(for: .milliseconds(delayMs))
        window.layoutIfNeeded()
        window.displayIfNeeded()
    }
}
#endif
