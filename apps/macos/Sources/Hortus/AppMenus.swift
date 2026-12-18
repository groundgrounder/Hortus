import AppKit
import HortusApple
import HortusCore
import SwiftUI

enum RecentFolderMenuFormatting {
    struct Item: Identifiable, Equatable {
        let path: String
        let title: String
        let toolTip: String
        var id: String { path }
    }

    static func displayItems(for recent: [VaultState], limit: Int = .max) -> [Item] {
        let urls = recent.prefix(limit).map { URL(fileURLWithPath: $0.path, isDirectory: true) }
        let counts = Dictionary(grouping: urls, by: \.lastPathComponent).mapValues(\.count)
        return zip(recent, urls).map { entry, url in
            let name = url.lastPathComponent.isEmpty ? url.path : url.lastPathComponent
            let parent = (url.deletingLastPathComponent().path as NSString).abbreviatingWithTildeInPath
            let title = counts[url.lastPathComponent, default: 0] > 1 ? "\(name) — \(parent)" : name
            return Item(path: entry.path, title: title, toolTip: (entry.path as NSString).abbreviatingWithTildeInPath)
        }
    }
}

@MainActor
enum DockMenuBuilder {
    static func buildMenu(for application: ApplicationWorkspace) -> NSMenu {
        let active = application.active
        let folder = application.activeStandalone == nil && active?.workspace.root != nil && active?.closing == false
            ? active : application.liveFolderRecordsByRecency.first
        return buildMenu(
            recent: application.recent,
            newNote: folder.map { record in
                { [weak application, weak record] in
                    guard let application, let record, !record.closing, record.workspace.root != nil else { return }
                    application.activate(record)
                    record.workspace.requestNewNote()
                }
            },
            openFolder: { [weak application] in application?.chooseFolder() },
            openFile: { [weak application] in application?.chooseFiles() },
            openRecent: { [weak application] path in Task { await application?.openFolder(path) } }
        )
    }

    static func buildMenu(
        recent: [VaultState],
        newNote: (() -> Void)?,
        openFolder: @escaping () -> Void,
        openFile: @escaping () -> Void,
        openRecent: @escaping (String) -> Void
    ) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.addItem(ActionItem(title: L10n.string("New Note…"), action: newNote))
        menu.addItem(ActionItem(title: L10n.string("Open Folder…"), action: openFolder))
        menu.addItem(ActionItem(title: L10n.string("Open File…"), action: openFile))
        let folders = RecentFolderMenuFormatting.displayItems(for: recent, limit: 6)
        if !folders.isEmpty {
            menu.addItem(.separator())
            menu.addItem(.sectionHeader(title: L10n.string("Recent Folders")))
            for folder in folders {
                let item = ActionItem(title: folder.title) { openRecent(folder.path) }
                item.toolTip = folder.toolTip
                menu.addItem(item)
            }
        }
        return menu
    }

    private final class ActionItem: NSMenuItem {
        private let run: (() -> Void)?

        init(title: String, action: (() -> Void)?) {
            run = action
            super.init(title: title, action: #selector(runDockAction), keyEquivalent: "")
            target = self
            isEnabled = action != nil
        }

        required init(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

        @MainActor @objc private func runDockAction() {
            guard let run else { return }
            InspectionWindowPolicy.activateAppIfNeeded(ignoringOtherApps: true)
            run()
        }
    }
}

@MainActor
struct HelpMenuActions {
    enum Destination {
        case repository, issues, license, thirdPartyLicenses
    }

    var bundle: Bundle = .main
    var openURLHandler: (URL) -> Void = { NSWorkspace.shared.open($0) }

    func url(for destination: Destination) -> URL? {
        switch destination {
        case .repository: URL(string: "https://github.com/groundgrounder/Hortus")
        case .issues: URL(string: "https://github.com/groundgrounder/Hortus/issues")
        case .license: bundle.url(forResource: "LICENSE", withExtension: "txt")
        case .thirdPartyLicenses: bundle.url(forResource: "ThirdPartyNotices", withExtension: "txt")
        }
    }

    func open(_ destination: Destination) {
        if let url = url(for: destination) { openURLHandler(url) }
    }
}

@MainActor
struct MarkdownMenuTarget {
    let document: NoteDocument?
    let isFocusedOnDiagram: Bool

    init(application: ApplicationWorkspace) {
        let workspace = application.active?.workspace ?? application.initial.workspace
        if let standalone = application.activeStandalone {
            document = standalone.document
            isFocusedOnDiagram = standalone.focusSession != nil
        } else {
            document = workspace.current?.document
            isFocusedOnDiagram = workspace.focusSession != nil
        }
    }

    var canCopyMarkdownSource: Bool {
        document?.isMarkdown == true && document?.reading == true
    }

    var canFormat: Bool {
        guard let document else { return false }
        return document.isMarkdown && !document.reading && !isFocusedOnDiagram
            && !document.formatToolbarState.isFullyDisabled
    }

    var canFormatBlocks: Bool {
        canFormat && document?.formatToolbarState.isBlockFormattingDisabled == false
    }

    func canFormat(_ action: MarkdownFormatAction) -> Bool {
        canFormat && document?.formatToolbarState.isEnabled(action) == true
    }

    func copyMarkdownSource() {
        guard canCopyMarkdownSource else { return }
        document?.mountedTextView?.copyMarkdown(nil)
    }

    func perform(_ action: MarkdownFormatAction) {
        guard canFormat(action) else { return }
        _ = editorForMenuAction()?.applyFormatAction(action)
    }

    func toggleTask() {
        guard canFormatBlocks, let editor = editorForMenuAction() else { return }
        editor.editorActions.toggleTask(in: editor)
    }

    func alignTableSource() {
        guard canFormatBlocks else { return }
        editorForMenuAction()?.alignTableSource(nil)
    }

    private func editorForMenuAction() -> DiagramTextView? {
        editorForMenuAction(eventType: NSApp.currentEvent?.type, firstResponder: NSApp.keyWindow?.firstResponder)
    }

    func editorForMenuAction(eventType: NSEvent.EventType?, firstResponder: NSResponder?) -> DiagramTextView? {
        guard let editor = document?.mountedTextView, editor.isEditable, !editor.isReading,
              !editor.compositionActive else { return nil }
        let cell = firstResponder as? TableCellEditorTextView
        if cell?.hostTextView === editor, cell?.isComposing == true { return nil }
        if eventType == .keyDown, firstResponder !== editor, cell?.hostTextView !== editor { return nil }
        return editor
    }
}

@MainActor
final class FileMenuCloseItems: NSObject, NSMenuDelegate {
    private var installationScheduled = false
    nonisolated(unsafe) private weak var forwarding: (any NSMenuDelegate)?

    func installAfterMenuUpdate() {
        guard !installationScheduled else { return }
        installationScheduled = true
        DispatchQueue.main.async {
            self.installationScheduled = false
            self.install()
        }
    }

    private func install() {
        guard let file = NSApp.mainMenu?.items.compactMap(\.submenu).first(where: { menu in
            menu.items.contains { $0.keyEquivalent == "w" && $0.keyEquivalentModifierMask == .command }
                && menu.items.contains { $0.keyEquivalent == "n" && $0.keyEquivalentModifierMask == .command }
        }) else { return }
        if file.delegate !== self {
            forwarding = file.delegate
            file.delegate = self
        }
        removeSwiftUICloseItems(from: file)
    }

    override func responds(to selector: Selector!) -> Bool {
        if super.responds(to: selector) { return true }
        return MainActor.assumeIsolated { forwarding?.responds(to: selector) ?? false }
    }

    override func forwardingTarget(for selector: Selector!) -> Any? { forwarding }

    func menuNeedsUpdate(_ menu: NSMenu) {
        forwarding?.menuNeedsUpdate?(menu)
        removeSwiftUICloseItems(from: menu)
    }

    private func removeSwiftUICloseItems(from file: NSMenu) {
        let nativeCloseActions = [#selector(NSWindow.performClose(_:)), NSSelectorFromString("closeAll:")]
        for item in file.items where item.target == nil {
            if let action = item.action, nativeCloseActions.contains(action) { file.removeItem(item) }
        }
        while let last = file.items.last, last.isSeparatorItem { file.removeItem(last) }
    }
}

@MainActor
enum FormatMenuShortcuts {
    static func route(
        _ event: NSEvent, in menu: NSMenu?, target: MarkdownMenuTarget, firstResponder: NSResponder?
    ) -> Bool {
        let modifiers = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        guard let key = event.charactersIgnoringModifiers?.lowercased() else { return false }
        let canPerform: Bool
        switch (key, modifiers) {
        case ("b", .command): canPerform = target.canFormat(.bold)
        case ("i", .command): canPerform = target.canFormat(.italic)
        case ("\r", .command), ("t", [.shift, .option, .command]): canPerform = target.canFormatBlocks
        default: return false
        }
        let acceptedEditor = target.editorForMenuAction(eventType: .keyDown, firstResponder: firstResponder)
        guard !canPerform || acceptedEditor == nil else { return false }

        // NSWindow also asks sibling views about key equivalents. The editor's native
        // task and table commands would otherwise run while another field has focus.
        if key == "\r" || key == "t",
           let editor = target.document?.mountedTextView, editor.isEditable,
           let window = editor.window, window.firstResponder === firstResponder,
           let firstResponder {
            let editorOwnsFocus = firstResponder === editor
                || (firstResponder as? TableCellEditorTextView)?.hostTextView === editor
            if editorOwnsFocus || !firstResponder.performKeyEquivalent(with: event) {
                firstResponder.keyDown(with: event)
            }
            return true
        }

        let format = menu?.items.compactMap(\.submenu).first { $0.item(withTitle: L10n.string("Toggle Task")) != nil }
        guard let item = format?.items.first(where: {
            $0.keyEquivalent.lowercased() == key && $0.keyEquivalentModifierMask == modifiers
        }) else { return false }
        // AppKit can consume a matching key equivalent even when its menu item is disabled.
        // Remove the match for this dispatch so the responder receives the original event.
        let equivalent = item.keyEquivalent
        item.keyEquivalent = ""
        DispatchQueue.main.async { [weak item] in
            if item?.keyEquivalent.isEmpty == true { item?.keyEquivalent = equivalent }
        }
        return false
    }
}

#if DEBUG
@MainActor
enum MenuBarInspection {
    private struct Item: Encodable {
        let title: String
        let key: String
        let modifiers: UInt
        let enabled: Bool
        let hidden: Bool
        let separator: Bool
        let items: [Item]?

        init(_ item: NSMenuItem) {
            title = item.title
            key = item.keyEquivalent
            modifiers = item.keyEquivalentModifierMask.rawValue
            enabled = item.isEnabled
            hidden = item.isHidden
            separator = item.isSeparatorItem
            items = item.submenu?.items.map(Item.init)
        }
    }

    static func schedule(arguments: [String], ready: @escaping @MainActor () -> Bool) {
        let prefix = "--menubar-inspection="
        guard let argument = arguments.first(where: { $0.hasPrefix(prefix) }) else { return }
        let url = URL(fileURLWithPath: String(argument.dropFirst(prefix.count)))
        Task { @MainActor in
            do {
                for _ in 0..<100 where !ready() { try await Task.sleep(for: .milliseconds(50)) }
                guard InspectionWindowPolicy.isBackground, let menu = NSApp.mainMenu, ready() else {
                    throw CocoaError(.fileWriteUnknown)
                }
                // Allow SwiftUI's menu graph to publish the window-specific commands.
                try await Task.sleep(for: .milliseconds(250))
                updateForDisplay(menu)
                let encoder = JSONEncoder()
                encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
                try encoder.encode(menu.items.map(Item.init)).write(to: url)
                exit(EXIT_SUCCESS)
            } catch {
                fputs("Hortus menu bar inspection failed: \(error)\n", stderr)
                exit(EXIT_FAILURE)
            }
        }
    }

    private static func updateForDisplay(_ menu: NSMenu) {
        // Accessory applications never enter menu tracking during an inspection.
        menu.delegate?.menuNeedsUpdate?(menu)
        for submenu in menu.items.compactMap(\.submenu) { updateForDisplay(submenu) }
    }
}
#endif

struct MarkdownMenuCommands: View {
    let target: MarkdownMenuTarget

    var body: some View {
        Menu("Heading") {
            actions(MarkdownFormatAction.headingActions)
        }
        .disabled(!target.canFormatBlocks)
        Divider()
        actions(MarkdownFormatAction.inlineActions)
        Divider()
        actions(MarkdownFormatAction.linkActions)
        Divider()
        actions([.unorderedList, .orderedList, .taskList])
        Button("Toggle Task") { target.toggleTask() }
            .keyboardShortcut(.return, modifiers: .command)
            .disabled(!target.canFormatBlocks)
        actions([.blockquote])
        Divider()
        actions([.callout, .codeBlock, .blockMath, .table])
        Button("Align Table Source") { target.alignTableSource() }
            .keyboardShortcut("t", modifiers: [.shift, .option, .command])
            .disabled(!target.canFormatBlocks)
        actions([.diagram, .horizontalRule])
    }

    private func actions(_ actions: [MarkdownFormatAction]) -> some View {
        ForEach(actions, id: \.self) { action in
            Button(action.localizedTitle) { target.perform(action) }
                .keyboardShortcut(shortcut(for: action))
                .disabled(!target.canFormat(action))
        }
    }

    private func shortcut(for action: MarkdownFormatAction) -> KeyboardShortcut? {
        switch action {
        case .bold: KeyboardShortcut("b")
        case .italic: KeyboardShortcut("i")
        default: nil
        }
    }
}
