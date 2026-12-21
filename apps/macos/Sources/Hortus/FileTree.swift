import AppKit
import SwiftUI
import HortusCore

/// 原生大纲控件提供方向键、展开折叠、选择和 VoiceOver 树语义。
struct FileTree: NSViewRepresentable {
    @Environment(Workspace.self) private var workspace
    /// 为顶部轻量库名与新建按钮行预留的额外安全区顶边距；保持 `automaticallyAdjustsContentInsets = true` 以便原生滚动穿透顶栏。
    var topInset: CGFloat = 0
    var isTopGroup = true
    /// 文件树相对初始静止位置的向下滚动偏移（>= 0），用于让轻量库名行随列表同步平滑滚入顶栏背后并淡出。
    var onScrollOffsetChange: ((CGFloat) -> Void)? = nil

    func makeCoordinator() -> Coordinator { Coordinator(workspace: workspace) }

    func makeNSView(context: Context) -> NSScrollView {
        let outline = DrawingOutlineView()
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.headerView = nil
        outline.rowHeight = 30
        outline.intercellSpacing = NSSize(width: 0, height: 2)
        outline.indentationPerLevel = 14
        outline.style = .plain
        outline.selectionHighlightStyle = .regular
        outline.backgroundColor = .clear
        outline.allowsEmptySelection = true
        outline.autoresizesOutlineColumn = false
        outline.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        column.minWidth = 0
        outline.delegate = context.coordinator
        outline.dataSource = context.coordinator
        outline.setAccessibilityLabel(L10n.string("File tree"))
        outline.didDraw = { [weak workspace] in workspace?.treeDidDraw() }
        let scroll = FileTreeScrollView()
        scroll.documentView = outline
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.automaticallyAdjustsContentInsets = isTopGroup
        scroll.additionalSafeAreaInsets = NSEdgeInsets(top: topInset, left: 6, bottom: 8, right: 6)
        scroll.onScrollOffsetChange = onScrollOffsetChange
        scroll.installScrollObserver()
        scroll.syncOutlineWidth()
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        if scroll.automaticallyAdjustsContentInsets != isTopGroup {
            scroll.automaticallyAdjustsContentInsets = isTopGroup
        }
        if let treeScroll = scroll as? FileTreeScrollView {
            treeScroll.onScrollOffsetChange = onScrollOffsetChange
        }
        let desired = NSEdgeInsets(top: topInset, left: 6, bottom: 8, right: 6)
        if abs(scroll.additionalSafeAreaInsets.top - desired.top) > 0.25
            || abs(scroll.additionalSafeAreaInsets.left - desired.left) > 0.25
            || abs(scroll.additionalSafeAreaInsets.bottom - desired.bottom) > 0.25
            || abs(scroll.additionalSafeAreaInsets.right - desired.right) > 0.25 {
            scroll.additionalSafeAreaInsets = desired
        }
        guard let outline = scroll.documentView as? DrawingOutlineView else { return }
        context.coordinator.update(outline, version: workspace.treeVersion, selected: workspace.folderSelection ?? workspace.selected, root: workspace.root)
        (scroll as? FileTreeScrollView)?.syncOutlineWidth()
    }

    @MainActor final class Node: NSObject {
        var entry: TreeEntry
        var children: [Node] = []
        init(_ entry: TreeEntry) { self.entry = entry }
    }

    @MainActor final class Coordinator: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
        let workspace: Workspace
        var nodes: [String: Node] = [:]
        var roots: [Node] = []
        var version = -1
        var selected: String?
        var pendingSelection = false
        var root: String?
        var updating = false
        init(workspace: Workspace) { self.workspace = workspace }

        func update(_ outline: NSOutlineView, version: Int, selected: String?, root: String?) {
            updating = true
            defer { updating = false }
            if self.root != root {
                nodes = [:]; roots = []; self.root = root
                self.version = -1
                self.selected = nil
                pendingSelection = false
            }
            if self.version != version {
                let expanded = nodes.values.filter { outline.isItemExpanded($0) }.map { $0.entry.path }
                let focused = (outline.item(atRow: outline.selectedRow) as? Node)?.entry.path
                nodes = nodes.filter { workspace.entries[$0.key] != nil }
                for (path, entry) in workspace.entries {
                    if let node = nodes[path] { node.entry = entry; node.children = [] }
                    else { nodes[path] = Node(entry) }
                }
                roots = []
                for node in nodes.values {
                    if let parent = nodes[node.entry.parent] { parent.children.append(node) }
                    else if node.entry.parent.isEmpty { roots.append(node) }
                }
                func sort(_ list: inout [Node]) {
                    list.sort {
                        if $0.entry.directory != $1.entry.directory { return $0.entry.directory }
                        return $0.entry.name.localizedStandardCompare($1.entry.name) == .orderedAscending
                    }
                }
                sort(&roots)
                for node in nodes.values { sort(&node.children) }
                outline.reloadData()
                for path in expanded { if let node = nodes[path] { outline.expandItem(node) } }
                if let focused, let node = nodes[focused] {
                    let row = outline.row(forItem: node)
                    if row >= 0 { outline.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false) }
                }
                self.version = version
                outline.needsDisplay = true
            }
            if self.selected != selected {
                self.selected = selected
                pendingSelection = selected != nil
                if selected == nil { outline.deselectAll(nil) }
            }
            // 标签可能先于扫描结果恢复，等目标节点到达后再展开并选中。
            if pendingSelection, let selected, let node = nodes[selected] {
                var parent = node.entry.parent
                var chain: [Node] = []
                while let item = nodes[parent] { chain.insert(item, at: 0); parent = item.entry.parent }
                for item in chain { outline.expandItem(item) }
                let row = outline.row(forItem: node)
                if row >= 0 {
                    outline.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
                    outline.scrollRowToVisible(row)
                    pendingSelection = false
                }
            }
            (outline.enclosingScrollView as? FileTreeScrollView)?.syncOutlineWidth()
        }

        func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
            (item as? Node)?.children.count ?? roots.count
        }
        func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
            ((item as? Node)?.children ?? roots)[index]
        }
        func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
            (item as? Node)?.entry.directory ?? false
        }
        func outlineView(_ outlineView: NSOutlineView, rowViewForItem item: Any) -> NSTableRowView? {
            FileTreeRowView()
        }

        func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?, item: Any) -> NSView? {
            guard let node = item as? Node else { return nil }
            let id = NSUserInterfaceItemIdentifier("file")
            let cell = outlineView.makeView(withIdentifier: id, owner: self) as? FileTreeCellView ?? FileTreeCellView()
            if cell.textField == nil {
                cell.identifier = id
                let text = NSTextField(labelWithString: "")
                text.font = .systemFont(ofSize: 13)
                text.lineBreakMode = .byTruncatingTail
                text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
                text.translatesAutoresizingMaskIntoConstraints = false
                let image = NSImageView()
                image.translatesAutoresizingMaskIntoConstraints = false
                cell.addSubview(image); cell.addSubview(text)
                cell.textField = text; cell.imageView = image
                NSLayoutConstraint.activate([
                    image.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 6),
                    image.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                    image.widthAnchor.constraint(equalToConstant: 15), image.heightAnchor.constraint(equalToConstant: 15),
                    text.leadingAnchor.constraint(equalTo: image.trailingAnchor, constant: 7),
                    text.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -12),
                    text.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                ])
            }
            let row = outlineView.row(forItem: item)
            let isRowSelected = row >= 0 && outlineView.isRowSelected(row)
            cell.textField?.stringValue = node.entry.name
            cell.imageView?.image = NSImage(systemSymbolName: HortusFile.symbolName(for: node.entry), accessibilityDescription: nil)
            cell.iconKind = node.entry.directory ? .folder : (HortusFile.isMermaid(node.entry.path) ? .diagram : .document)
            cell.syncAppearance(selected: isRowSelected)
            cell.setAccessibilityLabel(L10n.string("%@, %@", node.entry.name, HortusFile.accessibilityTypeName(for: node.entry)))
            cell.toolTip = node.entry.path
            return cell
        }
        /// 点选文件夹只更新新建目标（`folderSelection`）；点选笔记打开并把新建目标交回标签选中。
        /// 取消选中同样清空文件夹目标，避免顶栏按钮继续落在旧文件夹。
        func outlineViewSelectionDidChange(_ notification: Notification) {
            guard !updating, let outline = notification.object as? NSOutlineView else { return }
            guard outline.selectedRow >= 0,
                  let node = outline.item(atRow: outline.selectedRow) as? Node else {
                workspace.folderSelection = nil
                return
            }
            if node.entry.directory {
                workspace.folderSelection = node.entry.path
            } else {
                workspace.openNote(node.entry.path)
            }
        }

        /// 右键菜单：笔记项提供在新分栏打开、新建、重命名与移到废纸篓；
        /// 文件夹项提供新建、重命名与移到废纸篓；空白区域只提供库根的新建。
        func menu(for event: NSEvent, outline: NSOutlineView) -> NSMenu? {
            let location = outline.convert(event.locationInWindow, from: nil)
            let row = outline.row(at: location)
            let node = row >= 0 ? outline.item(atRow: row) as? Node : nil
            if row >= 0, node != nil, outline.selectedRow != row {
                // 右键仅同步高亮目标行（与 ⌘⌫ 对齐），不触发左键单选打开笔记，避免干扰「在新分栏打开」。
                updating = true
                outline.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
                updating = false
            }
            let entry = node?.entry
            let parent = entry.map { $0.directory ? $0.path : $0.parent } ?? ""
            let menu = NSMenu()
            menu.autoenablesItems = false
            if let entry, !entry.directory {
                let openSplit = NSMenuItem(
                    title: L10n.string("Open in New Split"),
                    action: #selector(openEntryInNewSplit),
                    keyEquivalent: ""
                )
                openSplit.target = self
                openSplit.representedObject = entry.path
                openSplit.isEnabled = workspace.canOpenNoteInNewSplit(entry.path)
                menu.addItem(openSplit)
                menu.addItem(.separator())
            }
            let newNote = NSMenuItem(title: L10n.string("New Note"), action: #selector(newNoteUnder), keyEquivalent: "")
            newNote.target = self
            newNote.representedObject = parent
            menu.addItem(newNote)
            let newFolder = NSMenuItem(title: L10n.string("New Folder"), action: #selector(newFolderUnder), keyEquivalent: "")
            newFolder.target = self
            newFolder.representedObject = parent
            menu.addItem(newFolder)
            if let entry {
                menu.addItem(.separator())
                let rename = NSMenuItem(title: L10n.string("Rename"), action: #selector(renameEntry), keyEquivalent: "")
                rename.target = self
                rename.representedObject = entry.path
                menu.addItem(rename)
                let trash = NSMenuItem(title: L10n.string("Move to Trash"), action: #selector(trashEntry), keyEquivalent: "")
                trash.target = self
                trash.representedObject = entry.path
                menu.addItem(trash)
            }
            return menu.items.isEmpty ? nil : menu
        }

        @objc private func openEntryInNewSplit(_ item: NSMenuItem) {
            guard let path = item.representedObject as? String, !path.isEmpty else { return }
            workspace.openNoteInNewSplit(path)
        }

        @objc private func newNoteUnder(_ item: NSMenuItem) {
            workspace.requestNewNote(parent: item.representedObject as? String ?? "")
        }
        @objc private func newFolderUnder(_ item: NSMenuItem) {
            workspace.requestNewFolder(parent: item.representedObject as? String ?? "")
        }
        @objc private func renameEntry(_ item: NSMenuItem) {
            workspace.requestRename(path: item.representedObject as? String ?? "")
        }
        @objc private func trashEntry(_ item: NSMenuItem) {
            workspace.requestTrash(path: item.representedObject as? String ?? "")
        }

        /// 仅当大纲自身是 firstResponder 且有选中项时，⌘⌫ 触发移到废纸篓；
        /// 绝不干扰正文编辑器与终端的删除键。
        func trashSelection(outline: NSOutlineView) -> Bool {
            guard outline.selectedRow >= 0,
                  let node = outline.item(atRow: outline.selectedRow) as? Node else { return false }
            workspace.requestTrash(path: node.entry.path)
            return true
        }
     }
 }
 
 @MainActor final class FileTreeScrollView: NSScrollView {
     private var lastTopInset: CGFloat = 0
     private var reportPending = false
     private var lastReportedScrollOffset: CGFloat = -1
     private var syncingOutlineWidth = false
     private nonisolated(unsafe) var boundsObserver: NSObjectProtocol?
     var onScrollOffsetChange: ((CGFloat) -> Void)?

     var availableDocumentWidth: CGFloat {
         let left = max(contentInsets.left, additionalSafeAreaInsets.left)
         let right = max(contentInsets.right, additionalSafeAreaInsets.right)
         return max(0, contentView.bounds.width - left - right)
     }

     deinit {
         if let boundsObserver {
             NotificationCenter.default.removeObserver(boundsObserver)
         }
     }

     func installScrollObserver() {
         guard boundsObserver == nil else { return }
         contentView.postsBoundsChangedNotifications = true
         boundsObserver = NotificationCenter.default.addObserver(
             forName: NSView.boundsDidChangeNotification,
             object: contentView,
             queue: .main
         ) { [weak self] _ in
             MainActor.assumeIsolated {
                 self?.reportScrollOffset()
             }
         }
         reportScrollOffset()
     }

     func reportScrollOffset() {
         guard !reportPending, onScrollOffsetChange != nil else { return }
         reportPending = true
         DispatchQueue.main.async { [weak self] in
             guard let self else { return }
             reportPending = false
             let offset = max(0, contentView.bounds.origin.y + contentInsets.top)
             guard abs(offset - lastReportedScrollOffset) > 0.25 else { return }
             lastReportedScrollOffset = offset
             onScrollOffsetChange?(offset)
         }
     }

     func syncOutlineWidth() {
         guard !syncingOutlineWidth, let outline = documentView as? DrawingOutlineView else { return }
         let targetWidth = availableDocumentWidth
         guard targetWidth > 0 else { return }
         syncingOutlineWidth = true
         defer { syncingOutlineWidth = false }

         if let column = outline.outlineTableColumn ?? outline.tableColumns.first {
             if column.minWidth > 0 { column.minWidth = 0 }
             if abs(column.maxWidth - targetWidth) > 0.25 { column.maxWidth = targetWidth }
             if abs(column.width - targetWidth) > 0.25 { column.width = targetWidth }
         }
         if abs(outline.frame.origin.x) > 0.25 {
             outline.setFrameOrigin(NSPoint(x: 0, y: outline.frame.origin.y))
         }
         if abs(outline.frame.width - targetWidth) > 0.25 {
             outline.setFrameSize(NSSize(width: targetWidth, height: outline.frame.height))
         }
         let desiredOriginX = -contentInsets.left
         if abs(contentView.bounds.origin.x - desiredOriginX) > 0.25 {
             contentView.scroll(to: NSPoint(x: desiredOriginX, y: contentView.bounds.origin.y))
             reflectScrolledClipView(contentView)
         }
         outline.enumerateAvailableRowViews { rowView, _ in
             if abs(rowView.frame.origin.x) > 0.25 || abs(rowView.frame.width - targetWidth) > 0.25 {
                 rowView.frame = NSRect(x: 0, y: rowView.frame.origin.y, width: targetWidth, height: rowView.frame.height)
                 rowView.needsDisplay = true
             }
         }
     }

     override func tile() {
         super.tile()
         let currentTopInset = contentInsets.top
         if abs(currentTopInset - lastTopInset) > 0.25 {
             let wasAtTop = abs(contentView.bounds.origin.y + lastTopInset) <= 1.0
             lastTopInset = currentTopInset
             if wasAtTop {
                 contentView.scroll(to: NSPoint(x: -contentInsets.left, y: -currentTopInset))
                 reflectScrolledClipView(contentView)
             }
         }
         syncOutlineWidth()
         reportScrollOffset()
     }

     override func layout() {
         super.layout()
         syncOutlineWidth()
     }

     override func setFrameSize(_ newSize: NSSize) {
         super.setFrameSize(newSize)
         syncOutlineWidth()
     }

     override func viewDidMoveToWindow() {
         super.viewDidMoveToWindow()
         syncOutlineWidth()
         if window != nil {
             DispatchQueue.main.async { [weak self] in
                 self?.syncOutlineWidth()
             }
         }
     }
 }

 @MainActor final class DrawingOutlineView: NSOutlineView {
     var didDraw: (() -> Void)?
     override func setFrameSize(_ newSize: NSSize) {
         var adjusted = newSize
         if let scroll = enclosingScrollView as? FileTreeScrollView {
             let targetWidth = scroll.availableDocumentWidth
             if targetWidth > 0 {
                 adjusted.width = targetWidth
             }
         }
         super.setFrameSize(adjusted)
     }
     override func tile() {
         super.tile()
         (enclosingScrollView as? FileTreeScrollView)?.syncOutlineWidth()
     }
     override func resize(withOldSuperviewSize oldSize: NSSize) {
         super.resize(withOldSuperviewSize: oldSize)
         (enclosingScrollView as? FileTreeScrollView)?.syncOutlineWidth()
     }
     override func reloadData() {
         super.reloadData()
         (enclosingScrollView as? FileTreeScrollView)?.syncOutlineWidth()
     }
     override func expandItem(_ item: Any?, expandChildren: Bool) {
         super.expandItem(item, expandChildren: expandChildren)
         (enclosingScrollView as? FileTreeScrollView)?.syncOutlineWidth()
     }
     override func collapseItem(_ item: Any?, collapseChildren: Bool) {
         super.collapseItem(item, collapseChildren: collapseChildren)
         (enclosingScrollView as? FileTreeScrollView)?.syncOutlineWidth()
     }
    override func menu(for event: NSEvent) -> NSMenu? {
        (delegate as? FileTree.Coordinator)?.menu(for: event, outline: self) ?? super.menu(for: event)
    }
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.type == .keyDown, event.modifierFlags.contains(.command),
           event.charactersIgnoringModifiers == "\u{7f}",
           self === window?.firstResponder,
           let coordinator = delegate as? FileTree.Coordinator {
            return coordinator.trashSelection(outline: self)
        }
        return super.performKeyEquivalent(with: event)
    }
     override func draw(_ dirtyRect: NSRect) {
         super.draw(dirtyRect)
         if numberOfRows > 0 { DispatchQueue.main.async { [weak self] in self?.didDraw?() } }
     }
 }

 /// 文件树自定义选中与悬停行视图：与 `ChromePalette.rowSelectionFill` 同源，
 /// 在浅色、深色、增强对比度及焦点切往正文时均保持统一的柔和强调色胶囊选中态。
 @MainActor final class FileTreeRowView: NSTableRowView {
     struct SelectionStyle {
         let fill: NSColor
         let border: NSColor
         let borderWidth: CGFloat
         let cornerRadius: CGFloat
     }

     private var tracking: NSTrackingArea?
     var isHovered = false {
         didSet {
             if isHovered != oldValue { needsDisplay = true }
         }
     }

     /// 固定 `.normal` 内景样式，防止 AppKit 把失焦选中行刷成灰底或反转文字颜色。
     override var interiorBackgroundStyle: NSView.BackgroundStyle { .normal }

     override var isSelected: Bool {
         didSet {
             if isSelected != oldValue {
                 syncCellAppearance()
                 needsDisplay = true
             }
         }
     }

     override func didAddSubview(_ subview: NSView) {
         super.didAddSubview(subview)
         syncCellAppearance()
     }

     override func updateTrackingAreas() {
         super.updateTrackingAreas()
         if let tracking { removeTrackingArea(tracking) }
         let area = NSTrackingArea(
             rect: bounds,
             options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
             owner: self,
             userInfo: nil
         )
         addTrackingArea(area)
         tracking = area
     }

     override func mouseEntered(with event: NSEvent) {
         super.mouseEntered(with: event)
         isHovered = true
     }

     override func mouseExited(with event: NSEvent) {
         super.mouseExited(with: event)
         isHovered = false
     }

     nonisolated static func selectionStyle(dark: Bool, increasedContrast: Bool, rowHeight: CGFloat) -> SelectionStyle {
         SelectionStyle(
             fill: ChromePalette.nsRowSelectionFill(dark: dark, increasedContrast: increasedContrast),
             border: ChromePalette.nsRowSelectionBorder(dark: dark, increasedContrast: increasedContrast),
             borderWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast),
             cornerRadius: min(ChromeMetrics.sidebarRowRadius, max(6, rowHeight / 2))
         )
     }

     private func appearanceFlags() -> (dark: Bool, increasedContrast: Bool) {
         let best = effectiveAppearance.bestMatch(from: [
             .darkAqua,
             .aqua,
             .accessibilityHighContrastDarkAqua,
             .accessibilityHighContrastAqua,
         ])
         let dark = best == .darkAqua || best == .accessibilityHighContrastDarkAqua
         let increasedContrast = best == .accessibilityHighContrastDarkAqua
             || best == .accessibilityHighContrastAqua
             || NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
         return (dark, increasedContrast)
     }

     private func syncCellAppearance() {
         for subview in subviews {
             (subview as? FileTreeCellView)?.syncAppearance(selected: isSelected)
         }
     }

     override func drawBackground(in dirtyRect: NSRect) {
         guard !isSelected, isHovered else { return }
         let (dark, increasedContrast) = appearanceFlags()
         let rect = bounds.insetBy(dx: 2, dy: 0.5)
         guard rect.width > 0, rect.height > 0 else { return }
         let radius = min(ChromeMetrics.sidebarRowRadius, rect.height / 2)
         let path = NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius)
         ChromePalette.nsRowHoverFill(dark: dark, increasedContrast: increasedContrast).setFill()
         path.fill()
     }

     override func drawSelection(in dirtyRect: NSRect) {
         guard selectionHighlightStyle != .none else { return }
         let (dark, increasedContrast) = appearanceFlags()
         let rect = bounds.insetBy(dx: 2, dy: 0.5)
         guard rect.width > 0, rect.height > 0 else { return }
         let style = Self.selectionStyle(dark: dark, increasedContrast: increasedContrast, rowHeight: rect.height)
         let path = NSBezierPath(roundedRect: rect, xRadius: style.cornerRadius, yRadius: style.cornerRadius)
         style.fill.setFill()
         path.fill()
         if increasedContrast {
             style.border.setStroke()
             path.lineWidth = style.borderWidth
             path.stroke()
         }
     }
 }

final class FileTreeCellView: NSTableCellView {
    enum IconKind { case folder, diagram, document }

    var iconKind: IconKind = .document

    private static let diagramTint = NSColor(name: nil) { appearance in
        let match = appearance.bestMatch(from: [.accessibilityHighContrastDarkAqua, .accessibilityHighContrastAqua, .darkAqua, .aqua])
        switch match {
        case .accessibilityHighContrastAqua:
            return NSColor(srgbRed: 0.02, green: 0.37, blue: 0.34, alpha: 1)
        case .accessibilityHighContrastDarkAqua:
            return NSColor(srgbRed: 0.44, green: 0.94, blue: 0.85, alpha: 1)
        case .darkAqua:
            return NSColor(srgbRed: 45.0 / 255, green: 212.0 / 255, blue: 191.0 / 255, alpha: 1)
        default:
            return NSColor(srgbRed: 13.0 / 255, green: 148.0 / 255, blue: 136.0 / 255, alpha: 1)
        }
    }

    func syncAppearance(selected: Bool) {
        textField?.font = .systemFont(ofSize: 13, weight: selected ? .medium : .regular)
        textField?.textColor = .labelColor
        imageView?.contentTintColor = switch iconKind {
        case .folder: .controlAccentColor
        case .diagram: Self.diagramTint
        case .document: selected ? .labelColor : .secondaryLabelColor
        }
    }
}

