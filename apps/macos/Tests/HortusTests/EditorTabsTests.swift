import AppKit
import SwiftUI
import Testing
@testable import Hortus

@Suite @MainActor
struct EditorTabsTests {
    @Test func capsuleFitsContentAndOverflowKeepsCurrentTabReadable() async throws {
        let workspace = Workspace()
        workspace.tabs = [NoteTab(path: "note.md", loading: false)]
        workspace.selected = "note.md"
        var width: CGFloat = 0
        let host = NSHostingView(rootView: HStack(spacing: 0) {
            EditorTabs(maximumWidth: 500)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            Spacer(minLength: 0)
        }.environment(workspace))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 500, height: 44),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        TestWindowSupport.present(window)
        defer { window.close() }
        try await settle(host)
        // M22 单层胶囊标签条占满中间列可用宽度以居中单标签胶囊，绝不超出 maximumWidth。
        #expect(width == 500)
        let singleButton = try #require(tabButtons(in: host).first)
        let singleButtonFrame = singleButton.convert(singleButton.bounds, to: host)
        #expect(singleButtonFrame.width > 50 && singleButtonFrame.width < ChromeMetrics.topbarSingleTabMaxWidth)
        #expect(abs(singleButtonFrame.midX - 250) < 24)

        workspace.selected = "long-note-title-11.md"
        workspace.tabs = (0..<12).map { NoteTab(path: "long-note-title-\($0).md", loading: false) }
        try await settle(host)
        #expect(width > 490 && width <= 500)
        // 窄轨道保留当前标签和完整宽度的可读项，并通过尾部菜单访问全部标签。
        #expect(scrollViews(in: host).isEmpty)
        let buttons = tabButtons(in: host)
        #expect(buttons.count < 12)
        #expect(buttons.count >= 2)
        for button in buttons {
            let frame = button.convert(button.bounds, to: host)
            #expect(frame.minX >= -0.5)
            #expect(frame.maxX <= 500.5)
        }
        for path in workspace.tabs.map(\.path) where buttons.contains(where: { $0.path == path }) {
            let slot = try #require(findView("editor-tab-slot-" + path, in: host))
            let frame = slot.convert(slot.bounds, to: host)
            #expect(frame.width >= ChromeMetrics.topbarMultiTabMinReadableWidth - 0.5)
        }

        workspace.selected = "long-note-title-0.md"
        try await settle(host)
        #expect(scrollViews(in: host).isEmpty)
        #expect(tabButtons(in: host).contains { $0.path == "long-note-title-0.md" })
        #expect(tabButtons(in: host).count < 12)

        for tab in workspace.tabs.dropFirst() { workspace.closeTab(tab.path) }
        try await settle(host)
        #expect(width == 500)
        let remainingButton = try #require(tabButtons(in: host).first)
        let remainingFrame = remainingButton.convert(remainingButton.bounds, to: host)
        #expect(abs(remainingFrame.midX - 250) < 24)
        workspace.closeTab()
        try await settle(host)
        #expect(workspace.tabs.isEmpty)
    }

    @Test func overflowMiddleSliceOmitsLeadingSeparatorOnFirstVisibleTab() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let paths = (1...12).map { String(format: "Note%02d.md", $0) }
        let selected = "Note07.md"
        let maxWidth: CGFloat = 420
        let innerWidth = max(1, maxWidth - TopbarTabsLayout.outerInset * 2)
        let visible = TopbarTabsLayout.visibleTabs(paths: paths, selected: selected, availableWidth: innerWidth)
        #expect(visible.showsOverflow)
        let firstVisible = try #require(visible.visiblePaths.first)
        let startIndex = try #require(paths.firstIndex(of: firstVisible))
        #expect(startIndex > 0)
        #expect(visible.visiblePaths.count >= 4)
        #expect(firstVisible != selected)

        let states = TopbarTabsLayout.itemStates(paths: visible.visiblePaths, selected: selected, hovered: nil)
        #expect(states.first?.showsLeadingSeparator == false)
        var expectedSeparators = 0
        for index in 1..<states.count {
            let expected = !states[index].isActive && !states[index - 1].isActive
            #expect(states[index].showsLeadingSeparator == expected)
            if expected { expectedSeparators += 1 }
        }
        #expect(expectedSeparators >= 1)

        let workspace = Workspace()
        workspace.tabs = paths.map { NoteTab(path: $0, loading: false) }
        workspace.selected = selected
        let host = NSHostingView(rootView: EditorTabs(maximumWidth: maxWidth).environment(workspace))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: maxWidth, height: 44),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        TestWindowSupport.present(window)
        defer { window.close() }
        try await settle(host)

        #expect(findView("editor-tab-separator-" + firstVisible, in: host) == nil)
        var renderedSeparators = 0
        for state in states.dropFirst() {
            let separator = findView("editor-tab-separator-" + state.path, in: host)
            #expect((separator != nil) == state.showsLeadingSeparator)
            if separator != nil { renderedSeparators += 1 }
        }
        #expect(renderedSeparators == expectedSeparators)
    }

    private func settle(_ host: NSView) async throws {
        // 仅等待一次系统布局提交，不用于收取文件库批次。
        try await Task.sleep(for: .milliseconds(100))
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
    }

    private func scrollViews(in view: NSView) -> [NSScrollView] {
        (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap { scrollViews(in: $0) }
    }

    private func tabButtons(in view: NSView) -> [TabDragButton.Button] {
        (view as? TabDragButton.Button).map { [$0] } ?? view.subviews.flatMap { tabButtons(in: $0) }
    }

    private func findView(_ identifier: String, in view: NSView) -> NSView? {
        if view.identifier?.rawValue == identifier { return view }
        for child in view.subviews {
            if let found = findView(identifier, in: child) { return found }
        }
        return nil
    }
}
