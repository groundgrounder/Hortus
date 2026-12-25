import AppKit
import HortusCore
import SwiftUI
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct M19bTests {
    @Test func standaloneBindsMainFocusGuardOnFirstAttachment() async throws {
        TestWindowSupport.ensureBackgroundHost()
        let fixture = try CloseTests.Fixture()
        defer { fixture.cleanup() }
        let application = ApplicationWorkspace()
        application.core = fixture.core
        _ = await application.openExternalURLs([fixture.url], presentAlerts: false)
        let controller = try #require(application.standaloneRecords.first)
        let windowController = try #require(application.standaloneWindowControllers[controller.id])
        let window = try #require(windowController.window)
        defer { windowController.close() }
        #expect(controller.window === window)
        #expect(controller.focusGuard?.mode == .mainWindow)
        let focusGuard = try #require(controller.focusGuard)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
        try await Task.sleep(for: .milliseconds(50))
        #expect(controller.focusGuard === focusGuard)
        #expect(window.delegate === windowController)
        #expect(window.identifier != ToolbarFocusGuard.settingsIdentifier)
        await withCheckedContinuation { done in application.beginShutdownCleanup { done.resume() } }
    }

    // MARK: - A2.1 Quick Open 自适应紧凑高度、焦点环清理与键盘交互零回归

    @Test func quickOpenCompactHeightFocusRingClearedAndKeyboardNavigation() async throws {
        _ = NSApplication.shared
        // 1. 紧凑自适应列表高度：0 条为 0，1–5 条按条数紧凑收敛（远小于 360 pt），大量结果封顶 360 pt
        #expect(QuickOpenLayout.listHeight(resultCount: 0) == 0)
        let oneRow = QuickOpenLayout.listHeight(resultCount: 1)
        let twoRows = QuickOpenLayout.listHeight(resultCount: 2)
        let fiveRows = QuickOpenLayout.listHeight(resultCount: 5)
        let twentyRows = QuickOpenLayout.listHeight(resultCount: 20)
        #expect(oneRow > 40 && oneRow < 90, "单条结果高度应紧凑收敛，实测 \(oneRow)")
        #expect(twoRows > oneRow && twoRows < 140)
        #expect(fiveRows > twoRows && fiveRows < QuickOpenLayout.maxListHeight)
        #expect(twentyRows == QuickOpenLayout.maxListHeight)
        #expect(QuickOpenLayout.listHeight(resultCount: 1, measuredContentHeight: 62) == 62)
        #expect(QuickOpenLayout.listHeight(resultCount: 20, measuredContentHeight: 920) == QuickOpenLayout.maxListHeight)

        // 2. NativeSearchField 默认关闭原生粗蓝焦点环
        let directField = NativeSearchField()
        #expect(directField.focusRingType == .none)

        // 3. 真实 Workspace + NativeSearchField 上下选择、回车打开、Esc 关闭零回归
        let temp = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-m19b-qo-\(UUID().uuidString)")
        let vault = temp.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: temp) }

        try "# Alpha Guide\n\nAlpha content.\n".write(to: vault.appendingPathComponent("alpha.md"), atomically: true, encoding: .utf8)
        try "# Beta Guide\n\nBeta content.\n".write(to: vault.appendingPathComponent("beta.md"), atomically: true, encoding: .utf8)
        try "# Gamma Notes\n\nGamma content.\n".write(to: vault.appendingPathComponent("gamma.md"), atomically: true, encoding: .utf8)

        let core = try WorkspaceCore.inDirectories(
            config: temp.appendingPathComponent("config").path,
            cache: temp.appendingPathComponent("cache").path
        )
        let application = ApplicationWorkspace()
        application.core = core
        let record = application.initial
        application.configure(record)
        let context = VaultContext(handle: try core.openVault(path: vault.path))
        application.contexts[context.root] = context
        await record.workspace.attach(context, state: nil)
        defer { context.handle.close() }

        let deadline = ContinuousClock.now + .seconds(5)
        while context.searchIndexReadyMilliseconds == nil, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }

        let workspace = record.workspace
        workspace.presentQuickOpen()
        workspace.updateQuickOpen(query: "Guide", marked: false)
        await workspace.waitForSearchTasks()
        #expect(workspace.quickOpenVisible)
        #expect(workspace.quickOpenResults.count == 2)
        #expect(workspace.quickOpenSelection == 0)

        // 通过 SearchInput.Coordinator 验证方向键 / 回车 / Esc 路由
        let coordinator = SearchInput.Coordinator(onChange: { _, _ in }, onFocusChange: nil)
        let field = NativeSearchField()
        field.delegate = coordinator
        field.onMove = { workspace.moveQuickOpenSelection($0) }
        field.onSubmit = { workspace.activateQuickOpenSelection() }
        field.onDismiss = { workspace.dismissQuickOpen() }
        let dummyEditor = NSTextView()

        #expect(coordinator.control(field, textView: dummyEditor, doCommandBy: #selector(NSResponder.moveDown(_:))))
        #expect(workspace.quickOpenSelection == 1)
        #expect(coordinator.control(field, textView: dummyEditor, doCommandBy: #selector(NSResponder.moveUp(_:))))
        #expect(workspace.quickOpenSelection == 0)

        // 下移选中第二项并回车打开
        #expect(coordinator.control(field, textView: dummyEditor, doCommandBy: #selector(NSResponder.moveDown(_:))))
        let expectedPath = workspace.quickOpenResults[workspace.quickOpenSelection].path
        #expect(coordinator.control(field, textView: dummyEditor, doCommandBy: #selector(NSResponder.insertNewline(_:))))
        #expect(!workspace.quickOpenVisible)
        #expect(workspace.selected == expectedPath)

        // 再次唤起后按 Esc 关闭
        workspace.presentQuickOpen()
        #expect(workspace.quickOpenVisible)
        #expect(coordinator.control(field, textView: dummyEditor, doCommandBy: #selector(NSResponder.cancelOperation(_:))))
        #expect(!workspace.quickOpenVisible)
    }

    // MARK: - A2.2 左侧栏 `+` 按钮启动不误抢焦点蓝框，同时保留主动键盘导航与点击可达

    @Test func focusGuardPreventsSpuriousSidebarAddButtonFocusWhileAllowingUserNavigation() async throws {
        let fixture = try EditingTests.Fixture("# Focus Guard Test\n\nBody text.\n")
        try await fixture.ready()
        let window = fixture.window
        let contentView = try #require(window.contentView)

        // 模拟左侧栏 TabStrip 的 `+` 按钮（含辅助功能标识符和标签两种识别路径）
        let addButtonByID = NSButton(title: "+", target: nil, action: nil)
        addButtonByID.frame = NSRect(x: 200, y: 540, width: 26, height: 26)
        addButtonByID.setAccessibilityIdentifier("group-add-button")
        contentView.addSubview(addButtonByID)

        let addButtonByLabel = NSButton(title: "", target: nil, action: nil)
        addButtonByLabel.frame = NSRect(x: 240, y: 540, width: 26, height: 26)
        addButtonByLabel.setAccessibilityLabel(L10n.string("Add Tool"))
        contentView.addSubview(addButtonByLabel)

        var simulatedEvent: NSEvent? = nil
        let guardObj = ToolbarFocusGuard(window: window, currentEventProvider: { simulatedEvent })
        #expect(guardObj.isGuardedChromeControl(addButtonByID, of: window))
        #expect(guardObj.isGuardedChromeControl(addButtonByLabel, of: window))
        #expect(!guardObj.isGuardedChromeControl(fixture.view, of: window))

        // 1. 非用户主动触发（窗口启动 / 自动激活，currentEvent == nil）：焦点不得停留在 `+` 按钮上，应交回正文编辑器
        simulatedEvent = nil
        window.makeFirstResponder(addButtonByID)
        try await Task.sleep(for: .milliseconds(30))
        #expect(window.firstResponder !== addButtonByID)
        #expect(window.firstResponder === fixture.view)

        // 通过辅助功能标签识别的 `+` 按钮同样被拦截并交回正文
        window.makeFirstResponder(addButtonByLabel)
        try await Task.sleep(for: .milliseconds(30))
        #expect(window.firstResponder !== addButtonByLabel)
        #expect(window.firstResponder === fixture.view)

        // 2. 用户主动按 Tab 导航时，允许 `+` 按钮获得并保持焦点
        let tabEvent = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "\t", charactersIgnoringModifiers: "\t",
            isARepeat: false, keyCode: 48
        ))
        simulatedEvent = tabEvent
        window.makeFirstResponder(addButtonByID)
        try await Task.sleep(for: .milliseconds(30))
        #expect(window.firstResponder === addButtonByID)

        // 3. 普通鼠标点击壳层按钮不滞留蓝色键盘焦点环，点击后焦点自动交回正文
        let clickEvent = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            eventNumber: 1, clickCount: 1, pressure: 1
        ))
        simulatedEvent = clickEvent
        window.makeFirstResponder(addButtonByLabel)
        try await Task.sleep(for: .milliseconds(30))
        #expect(window.firstResponder !== addButtonByLabel)
        #expect(window.firstResponder === fixture.view)

        await fixture.close()
    }

    // 轻量真实 NSToolbar 代理，供验证 ToolbarFocusGuard 基于已注册工具栏项的归属判定（无私有类名嗅探）。
    @MainActor
    private final class MockToolbarDelegate: NSObject, NSToolbarDelegate {
        let itemID = NSToolbarItem.Identifier("mock-sidebar-toggle")
        let button: NSButton
        init(button: NSButton) {
            self.button = button
            super.init()
        }
        func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [itemID] }
        func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [itemID] }
        func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier, willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
            guard itemIdentifier == itemID else { return nil }
            let item = NSToolbarItem(itemIdentifier: itemID)
            item.view = button
            return item
        }
    }

    @Test func toolbarFocusGuardClearsMacOS27TitlebarToolbarAndSettingsDefaultRingsWhilePreservingKeyboardNav() async throws {
        // 1. 真实 NSToolbar 注册项与鼠标点击防滞留
        let fixture = try EditingTests.Fixture("# Focus\n\nBody.\n")
        try await fixture.ready()
        let window = fixture.window

        let sidebarToggle = NSButton(title: "", target: nil, action: nil)
        sidebarToggle.frame = NSRect(x: 8, y: 4, width: 28, height: 24)
        let toolbarDelegate = MockToolbarDelegate(button: sidebarToggle)
        let toolbar = NSToolbar(identifier: "mock-focus-guard-toolbar")
        toolbar.delegate = toolbarDelegate
        window.toolbar = toolbar
        window.layoutIfNeeded()

        var simulatedEvent: NSEvent? = nil
        let mainGuard = ToolbarFocusGuard(window: window, mode: .mainWindow, currentEventProvider: { simulatedEvent })
        #expect(mainGuard.isInToolbar(sidebarToggle, of: window))
        #expect(mainGuard.isGuardedChromeControl(sidebarToggle, of: window))

        // 鼠标点击工具栏按钮后不留蓝色焦点环，交回正文
        let clickEvent = try #require(NSEvent.mouseEvent(
            with: .leftMouseUp, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            eventNumber: 2, clickCount: 1, pressure: 0
        ))
        simulatedEvent = clickEvent
        window.makeFirstResponder(sidebarToggle)
        try await Task.sleep(for: .milliseconds(35))
        #expect(window.firstResponder !== sidebarToggle)
        #expect(window.firstResponder === fixture.view)

        // 真实键盘 ⇧Tab 与 ⌃F2 保留工具栏焦点导航
        let shiftTab = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.shift],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "\u{19}", charactersIgnoringModifiers: "\t",
            isARepeat: false, keyCode: 48
        ))
        simulatedEvent = shiftTab
        window.makeFirstResponder(sidebarToggle)
        try await Task.sleep(for: .milliseconds(35))
        #expect(window.firstResponder === sidebarToggle)

        let ctrlF2 = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.control],
            timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "", charactersIgnoringModifiers: "",
            isARepeat: false, keyCode: 120
        ))
        simulatedEvent = ctrlF2
        window.makeFirstResponder(sidebarToggle)
        try await Task.sleep(for: .milliseconds(35))
        #expect(window.firstResponder === sidebarToggle)
        await fixture.close()

        // 2. 设置窗口专用 .settings 模式：打开或点击按钮不留默认蓝框，但不拦文本输入框，且保留 Tab 导航
        let settingsWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 680, height: 600),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        settingsWindow.isReleasedWhenClosed = false
        let settingsContent = NSView(frame: NSRect(x: 0, y: 0, width: 680, height: 600))
        settingsWindow.contentView = settingsContent
        let rescanButton = NSButton(title: "Rescan", target: nil, action: nil)
        rescanButton.frame = NSRect(x: 12, y: 540, width: 80, height: 26)
        let commandField = NSTextField(frame: NSRect(x: 120, y: 540, width: 240, height: 24))
        settingsContent.addSubview(rescanButton)
        settingsContent.addSubview(commandField)

        var settingsEvent: NSEvent? = nil
        let settingsGuard = ToolbarFocusGuard(window: settingsWindow, mode: .settings, currentEventProvider: { settingsEvent })
        #expect(settingsGuard.isGuardedChromeControl(rescanButton, of: settingsWindow))
        #expect(!settingsGuard.isGuardedChromeControl(commandField, of: settingsWindow))

        // 窗口打开时默认落在按钮上的焦点被清空，无残留蓝框
        settingsEvent = nil
        settingsWindow.makeFirstResponder(rescanButton)
        try await Task.sleep(for: .milliseconds(35))
        #expect(settingsWindow.firstResponder !== rescanButton)

        // 点击文本输入框正常获焦
        settingsWindow.makeFirstResponder(commandField)
        try await Task.sleep(for: .milliseconds(35))
        #expect(settingsWindow.firstResponder !== rescanButton)
        let focusedInField = settingsWindow.firstResponder === commandField
            || (settingsWindow.firstResponder as? NSView)?.isDescendant(of: commandField) == true
        #expect(focusedInField)

        // 真实按 Tab 切到按钮时允许保留焦点导航
        let settingsTab = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: settingsWindow.windowNumber, context: nil,
            characters: "\t", charactersIgnoringModifiers: "\t",
            isARepeat: false, keyCode: 48
        ))
        settingsEvent = settingsTab
        settingsWindow.makeFirstResponder(rescanButton)
        try await Task.sleep(for: .milliseconds(35))
        #expect(settingsWindow.firstResponder === rescanButton)
        settingsWindow.close()
    }

    // MARK: - A2.3 全文搜索命中词高对比度高亮（浅 / 深 / 增强对比度三态 WCAG 2.1 + 越界安全）

    @Test func searchHighlightContrastAndOutOfBoundsSafety() throws {
        // 1. 三态 WCAG 2.1 对比度门禁：标准 >= 4.5:1，增强对比度 >= 7.0:1
        for dark in [false, true] {
            let surfaces = dark
                ? [ColorMath.darkCanvasBackground, SearchHighlightTheme.darkPanelSurface]
                : [ColorMath.lightCanvasBackground, SearchHighlightTheme.lightPanelSurface]
            for hc in [false, true] {
                let pal = SearchHighlightTheme.palette(dark: dark, increasedContrast: hc)
                let minRatio = hc ? 7.0 : 4.5
                for surface in surfaces {
                    let effectiveBg = ColorMath.composite(pal.background, over: surface, dark: dark)
                    let ratio = ColorMath.contrastRatio(foreground: pal.foreground, over: effectiveBg, dark: dark)
                    #expect(
                        ratio >= minRatio,
                        "搜索高亮对比度不足 (dark=\(dark), hc=\(hc)): \(ratio) < \(minRatio)"
                    )
                    // 验证高亮底色与周围面板底色存在明显视觉区分
                    let bgComp = ColorMath.srgbComponents(of: effectiveBg, dark: dark)
                    let surfComp = ColorMath.srgbComponents(of: surface, dark: dark)
                    let colorDist = hypot(hypot(bgComp.r - surfComp.r, bgComp.g - surfComp.g), bgComp.b - surfComp.b)
                    #expect(colorDist >= 0.14, "搜索高亮底色视觉区分不足 (dark=\(dark), hc=\(hc)): dist=\(colorDist)")
                }
            }
        }

        // 2. 中英文摘要高亮：换行/制表符平铺后 UTF-16 偏移准确且施加 semibold + 前景/背景色
        let match = SearchTextMatch(
            start: 105,
            length: 4,
            snippet: "行首\n测试高亮片段\t结束",
            snippetStart: 100
        )
        let attr = SearchHighlightTheme.attributedSnippet(for: match, fontSize: 13, dark: false, increasedContrast: false)
        #expect(attr.string == "行首 测试高亮片段 结束")
        #expect(attr.attribute(.backgroundColor, at: 5, effectiveRange: nil) != nil)
        #expect(attr.attribute(.backgroundColor, at: 0, effectiveRange: nil) == nil)
        let font = try #require(attr.attribute(.font, at: 5, effectiveRange: nil) as? NSFont)
        let weight = NSFontManager.shared.weight(of: font)
        #expect(weight >= 8, "命中词应加粗至 semibold 级别")

        // 3. 越界与异常偏移安全防护（负起点、零长度、超出末尾）
        let edgeCases = [
            SearchTextMatch(start: 5, length: 4, snippet: "short", snippetStart: 10),
            SearchTextMatch(start: 10, length: 0, snippet: "short", snippetStart: 10),
            SearchTextMatch(start: 12, length: 99, snippet: "short", snippetStart: 10),
            SearchTextMatch(start: 50, length: 3, snippet: "short", snippetStart: 10),
        ]
        for bad in edgeCases {
            let safe = SearchHighlightTheme.attributedSnippet(for: bad)
            #expect(safe.string == "short")
            #expect(safe.attribute(.backgroundColor, at: 0, effectiveRange: nil) == nil)
        }

        // 4. Quick Open 多区间命中高亮与越界安全
        let qoAttr = SearchHighlightTheme.attributedQuickOpenText(
            "docs/architecture.md",
            ranges: [
                SearchMatchRange(start: 5, length: 4),
                SearchMatchRange(start: 99, length: 10),
                SearchMatchRange(start: 18, length: 0),
            ],
            fontSize: 13,
            baseWeight: .regular,
            dark: true,
            increasedContrast: true
        )
        #expect(qoAttr.attribute(.foregroundColor, at: 5, effectiveRange: nil) != nil)
        #expect(qoAttr.attribute(.foregroundColor, at: 0, effectiveRange: nil) == nil)
    }

    // MARK: - A2.4 Mermaid 悬浮 `专注` 轻量胶囊按钮、安全内边距、回调与无障碍兼容

    @Test func diagramFocusCapsuleButtonHoverBoundsCallbackAndAccessibility() async throws {
        let source = "Top\n\n```mermaid\nflowchart LR\n    A[Start] --> B[Process] --> C[End]\n```\n\nBottom\n"
        let fixture = try EditingTests.Fixture(source)
        try await fixture.ready()
        for _ in 0..<200 {
            if !fixture.view.diagramPending { break }
            try await Task.sleep(for: .milliseconds(10))
        }

        let block = try #require(fixture.view.blocks.first)
        let diagram = try #require(fixture.view.diagramViews[block.ordinal])
        var focusedCount = 0
        diagram.onFocus = { focusedCount += 1 }
        diagram.refreshHoverButtons()

        let button = diagram.inspectionFocusButton
        // 默认未悬停时隐藏
        #expect(button.isHidden)
        #expect(button.title == L10n.string("Focus"))
        #expect(button.accessibilityLabel() == L10n.string("Focus"))
        #expect(button.accessibilityRole() == .button)
        #expect(button.focusRingType == .none)

        // 悬停进入显示、位于画布右上安全内边距内且绝不越界
        let fakeEnter = try #require(NSEvent.enterExitEvent(
            with: .mouseEntered, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: fixture.window.windowNumber, context: nil, eventNumber: 0,
            trackingNumber: 0, userData: nil
        ))
        let fakeExit = try #require(NSEvent.enterExitEvent(
            with: .mouseExited, location: .zero, modifierFlags: [], timestamp: 0,
            windowNumber: fixture.window.windowNumber, context: nil, eventNumber: 0,
            trackingNumber: 0, userData: nil
        ))
        diagram.mouseEntered(with: fakeEnter)
        #expect(!button.isHidden)
        #expect(diagram.bounds.contains(button.frame), "专注按钮超出画布边界: \(button.frame) vs \(diagram.bounds)")
        #expect(button.frame.minY >= 4 && button.frame.maxX <= diagram.bounds.maxX - 4)
        #expect(button.frame.height == DiagramFocusCapsuleButton.preferredHeight)

        // 按钮自身悬停状态与三态样式
        button.mouseEntered(with: fakeEnter)
        #expect(button.isHovered)
        button.mouseExited(with: fakeExit)
        #expect(!button.isHovered)

        for dark in [false, true] {
            for hc in [false, true] {
                let normal = DiagramFocusCapsuleButton.style(dark: dark, increasedContrast: hc, hovered: false, highlighted: false)
                let hover = DiagramFocusCapsuleButton.style(dark: dark, increasedContrast: hc, hovered: true, highlighted: false)
                #expect(normal != hover, "悬停态应提供明确视觉反馈 (dark=\(dark), hc=\(hc))")
                #expect(normal.borderWidth == (hc ? 1.0 : 0.5))
            }
        }

        // 点击触发 onFocus 回调（使用 sendAction 避免无头测试宿主内 NSButton.performClick 的模态追踪副作用）
        #expect(button.sendAction(button.action, to: button.target))
        #expect(focusedCount == 1)

        // 极窄画布下自动退回紧凑图标胶囊且不越界
        let originalFrame = diagram.frame
        diagram.frame = NSRect(x: 0, y: 0, width: 72, height: 60)
        diagram.layout()
        #expect(button.compactIconOnly)
        #expect(diagram.bounds.contains(button.frame))
        diagram.frame = originalFrame
        diagram.layout()

        // 离屏绘制胶囊按钮零崩溃
        let rep = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: max(1, Int(ceil(button.bounds.width * 2))),
            pixelsHigh: max(1, Int(ceil(button.bounds.height * 2))),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        button.cacheDisplay(in: button.bounds, to: rep)

        // 离开画布后自动隐藏；无 onFocus 时进入也不显示
        diagram.mouseExited(with: fakeExit)
        #expect(button.isHidden)
        diagram.onFocus = nil
        diagram.mouseEntered(with: fakeEnter)
        #expect(button.isHidden)

        await fixture.close()
    }

    // MARK: - A2.5 全面板设计令牌与 `[[` 双链补全非激活弹窗/键盘插入零回归

    @Test func chromeTokensAndLinkCompletionNonActivatingInsertion() async throws {
        // 1. 统一设计令牌契约
        #expect(ChromeMetrics.floatingSurfaceRadius == 16.0)
        #expect(ChromeMetrics.popoverRadius == 12.0)
        #expect((6.0...8.0).contains(ChromeMetrics.rowRadius))
        #expect((6.0...8.0).contains(ChromeMetrics.compactRowRadius))
        #expect((6.0...8.0).contains(ChromeMetrics.controlRadius))
        #expect(ChromeMetrics.tabItemHeight == 26.0)
        #expect(ChromeMetrics.hairlineBorderWidth(increasedContrast: false) == 0.5)
        #expect(ChromeMetrics.hairlineBorderWidth(increasedContrast: true) == 1.0)
        #expect(ChromePalette.rowSelectionFill(increasedContrast: false) != ChromePalette.rowHoverFill(increasedContrast: false))
        #expect(ChromePalette.rowSelectionFill(increasedContrast: true) != ChromePalette.rowSelectionFill(increasedContrast: false))

        // 2. `[[` 双链补全：保持 canBecomeKey == false、上下键切换与回车插入零回归
        let fixture = try EditingTests.Fixture("See [[")
        try "# Architecture\n".write(
            to: fixture.vault.appendingPathComponent("architecture.md"),
            atomically: true, encoding: .utf8
        )
        try "# Roadmap\n".write(
            to: fixture.vault.appendingPathComponent("roadmap.md"),
            atomically: true, encoding: .utf8
        )
        let handle = try fixture.core.openVault(path: fixture.vault.path)
        defer { handle.close() }
        handle.updateSearchIndex(upserted: ["architecture.md", "roadmap.md", "note.md"], removed: [])
        fixture.coordinator.update(NoteText(
            text: fixture.document.text, path: fixture.path, vault: fixture.vault.path, fontSize: 15,
            service: fixture.service, core: nil, document: fixture.document,
            remember: { _, _ in }, knowledgeHandle: handle
        ))
        try await fixture.ready()
        fixture.window.makeFirstResponder(fixture.view)
        fixture.view.setSelectedRange(NSRange(location: (fixture.view.string as NSString).length, length: 0))

        fixture.view.linkCompletion.update(view: fixture.view, handle: handle, edited: true)
        let deadline = ContinuousClock.now + .seconds(3)
        while !fixture.view.linkCompletion.onScreen, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(15))
        }
        #expect(fixture.view.linkCompletion.onScreen)
        let popup = try #require(fixture.view.linkCompletion.activePanel)
        let host = try #require(popup.contentView)
        #expect(!popup.canBecomeKey)
        #expect(!popup.canBecomeMain)
        #expect(fixture.window.firstResponder === fixture.view)
        #expect(fixture.view.linkCompletion.results.count >= 2)
        #expect(fixture.view.linkCompletion.selected == 0)

        // 更改查询并清空，候选宿主仍属于同一个非激活浮窗。
        for query in ["a", ""] {
            fixture.view.insertText(query, replacementRange: NSRange(location: 6, length: fixture.view.string.utf16.count - 6))
            #expect(fixture.view.string == "See [[" + query)
            for _ in 0..<100 where !fixture.view.linkCompletion.onScreen {
                try await Task.sleep(for: .milliseconds(15))
            }
            #expect(fixture.view.linkCompletion.onScreen)
            #expect(fixture.view.linkCompletion.activePanel === popup)
            #expect(popup.contentView === host)
        }
        // 下方向键移动选中项
        let downEvent = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: fixture.window.windowNumber, context: nil,
            characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: 125
        ))
        #expect(fixture.view.linkCompletion.keyDown(downEvent, in: fixture.view))
        #expect(fixture.view.linkCompletion.selected == 1)
        #expect(fixture.view.linkCompletion.activePanel === popup)
        #expect(popup.contentView === host)
        let chosenTarget = try #require(fixture.view.linkCompletion.results.dropFirst().first?.insertTarget)

        // 回车接受补全并关闭浮窗
        let returnEvent = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: fixture.window.windowNumber, context: nil,
            characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36
        ))
        #expect(fixture.view.linkCompletion.keyDown(returnEvent, in: fixture.view))
        #expect(!fixture.view.linkCompletion.onScreen)
        #expect(fixture.view.string == "See [[\(chosenTarget)]]")

        await fixture.close()
    }
}
