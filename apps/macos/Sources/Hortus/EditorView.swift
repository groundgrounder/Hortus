import AppKit
import SwiftUI

enum TopbarTabsMode: Equatable, Sendable {
    case empty
    case single
    case multi
}

struct TopbarTabItemState: Equatable, Sendable {
    let path: String
    let isActive: Bool
    let isHovered: Bool
    let showsCapsuleSurface: Bool
    let showsCloseButton: Bool
    let showsLeadingSeparator: Bool
}

enum TopbarTabsLayout {
    nonisolated static func mode(tabCount: Int) -> TopbarTabsMode {
        switch tabCount {
        case ...0: .empty
        case 1: .single
        default: .multi
        }
    }

    nonisolated static func itemStates(
        paths: [String],
        selected: String?,
        hovered: String?
    ) -> [TopbarTabItemState] {
        let single = paths.count == 1
        return paths.enumerated().map { index, path in
            let isActive = single || path == selected
            let isHovered = path == hovered
            let showsClose = single ? isHovered : (isActive || isHovered)
            let showsSeparator: Bool
            if single || index == 0 {
                showsSeparator = false
            } else {
                let prev = paths[index - 1]
                let prevActive = prev == selected
                let prevHovered = prev == hovered
                showsSeparator = !isActive && !isHovered && !prevActive && !prevHovered
            }
            return TopbarTabItemState(
                path: path,
                isActive: isActive,
                isHovered: isHovered,
                showsCapsuleSurface: isActive,
                showsCloseButton: showsClose,
                showsLeadingSeparator: showsSeparator
            )
        }
    }

    /// 单标签居中胶囊宽度：优先 180...340 pt 舒展显示，并随可用宽度自适应收缩。
    nonisolated static func singleTabWidth(availableWidth: CGFloat, titleWidth: CGFloat) -> CGFloat {
        let usable = max(1, availableWidth)
        let preferred = max(
            max(ChromeMetrics.topbarSingleTabMinWidth, 236),
            min(ChromeMetrics.topbarSingleTabMaxWidth, ceil(titleWidth) + 92)
        )
        return min(usable, preferred)
    }

    /// 多标签宽度分配：空间充足时平分至上限 240 pt，超宽时锁定最小宽度并启用横向平滑滚动。
    nonisolated static func multiTabWidth(tabCount: Int, availableWidth: CGFloat) -> (tabWidth: CGFloat, overflows: Bool) {
        guard tabCount > 0 else { return (0, false) }
        let usable = max(1, availableWidth)
        let gaps = ChromeMetrics.topbarTabSpacing * CGFloat(max(0, tabCount - 1))
        let equal = (usable - gaps) / CGFloat(tabCount)
        if equal >= ChromeMetrics.topbarMultiTabMinWidth {
            return (min(ChromeMetrics.topbarMultiTabMaxWidth, equal), false)
        }
        return (min(ChromeMetrics.topbarMultiTabMinWidth, usable), true)
    }
}

struct EditorTabs: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    var maximumWidth: CGFloat
    @State private var hoveredPath: String?

    var body: some View {
        let tabs = workspace.tabs
        let mode = TopbarTabsLayout.mode(tabCount: tabs.count)
        if mode != .empty {
            let paths = tabs.map(\.path)
            let states = TopbarTabsLayout.itemStates(paths: paths, selected: workspace.selected, hovered: hoveredPath)
            let horizontalInset: CGFloat = 2
            let innerWidth = max(1, maximumWidth - horizontalInset * 2)
            let tabSizing: (width: CGFloat, overflows: Bool) = {
                if mode == .single, let only = tabs.first {
                    return (TopbarTabsLayout.singleTabWidth(availableWidth: innerWidth, titleWidth: measureTitleWidth(only.title)), false)
                }
                let result = TopbarTabsLayout.multiTabWidth(tabCount: tabs.count, availableWidth: innerWidth)
                return (result.tabWidth, result.overflows)
            }()
            ScrollViewReader { proxy in
                ScrollView(.horizontal) {
                    HStack(spacing: ChromeMetrics.topbarTabSpacing) {
                        ForEach(Array(zip(tabs, states)), id: \.0.id) { tab, state in
                            EditorTabCapsule(
                                tab: tab,
                                state: state,
                                width: tabSizing.width,
                                dark: colorScheme == .dark,
                                increasedContrast: contrast == .increased,
                                onHoverChanged: { isHovered in
                                    if isHovered {
                                        hoveredPath = tab.path
                                    } else if hoveredPath == tab.path {
                                        hoveredPath = nil
                                    }
                                }
                            )
                            .id(tab.path)
                        }
                    }
                    .padding(.horizontal, horizontalInset)
                    .padding(.vertical, 2)
                    .frame(minWidth: maximumWidth, alignment: .center)
                }
                .scrollIndicators(.hidden)
                .scrollDisabled(!tabSizing.overflows)
                .frame(width: maximumWidth, height: ChromeMetrics.topbarTabHeight + 4)
                .onAppear {
                    if let path = workspace.selected { proxy.scrollTo(path, anchor: .trailing) }
                }
                .onChange(of: workspace.selected) { _, path in
                    if let path { proxy.scrollTo(path, anchor: .trailing) }
                }
                .onChange(of: maximumWidth) { _, _ in
                    if let path = workspace.selected { proxy.scrollTo(path, anchor: .trailing) }
                }
                .onChange(of: tabs.count) { _, _ in
                    if let path = workspace.selected { proxy.scrollTo(path, anchor: .trailing) }
                }
            }
        }
    }

    private func measureTitleWidth(_ title: String) -> CGFloat {
        let font = NSFont.systemFont(ofSize: 12.5, weight: .medium)
        return ceil((title as NSString).size(withAttributes: [.font: font]).width)
    }
}

private struct EditorTabCapsule: View {
    @Environment(Workspace.self) private var workspace
    let tab: NoteTab
    let state: TopbarTabItemState
    let width: CGFloat
    let dark: Bool
    let increasedContrast: Bool
    let onHoverChanged: (Bool) -> Void
    @State private var closeHovered = false

    var body: some View {
        let showBalance = width >= 216
        HStack(spacing: 4) {
            if showBalance {
                Color.clear
                    .frame(width: 14, height: 1)
                    .allowsHitTesting(false)
            }
            TabDragButton(
                workspace: workspace,
                path: tab.path,
                title: tab.title,
                selected: state.isActive,
                hovered: state.isHovered
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityLabel(L10n.string("Open note %@", tab.title))
            .accessibilityAddTraits(state.isActive ? .isSelected : [])
            Button {
                workspace.closeTab(tab.path)
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(closeHovered ? .primary : .secondary)
                    .frame(width: 18, height: 18)
                    .background(
                        closeHovered ? ChromePalette.controlHoverFill(increasedContrast: increasedContrast) : .clear,
                        in: .circle
                    )
                    .contentShape(.circle)
            }
            .buttonStyle(.plain)
            .opacity(state.showsCloseButton ? 1 : 0)
            .allowsHitTesting(state.showsCloseButton)
            .onHover { closeHovered = $0 }
            .accessibilityLabel(L10n.string("Close %@", tab.title))
        }
        .padding(.leading, showBalance ? 8 : 10)
        .padding(.trailing, 5)
        .frame(width: width, height: ChromeMetrics.topbarTabHeight)
        .background { tabSurface }
        .overlay(alignment: .leading) {
            if state.showsLeadingSeparator {
                Rectangle()
                    .fill(ChromePalette.topbarTabSeparator(dark: dark, increasedContrast: increasedContrast))
                    .frame(width: ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast), height: 14)
                    .offset(x: -(ChromeMetrics.topbarTabSpacing / 2))
                    .allowsHitTesting(false)
            }
        }
        .contentShape(.capsule)
        .onHover(perform: onHoverChanged)
        .contextMenu { TabContextMenu(path: tab.path) }
        .help(tab.path)
        .animation(.easeOut(duration: 0.12), value: state.isHovered)
        .animation(.easeOut(duration: 0.12), value: state.isActive)
    }

    @ViewBuilder private var tabSurface: some View {
        if state.showsCapsuleSurface {
            if increasedContrast {
                Capsule()
                    .fill(ChromePalette.topbarActiveTabFill(dark: dark, increasedContrast: true))
                    .overlay {
                        Capsule()
                            .strokeBorder(
                                ChromePalette.topbarActiveTabBorder(dark: dark, increasedContrast: true),
                                lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                            )
                    }
            } else {
                Color.clear
                    .glassEffect(.regular, in: .capsule)
            }
        } else if state.isHovered {
            Capsule()
                .fill(ChromePalette.topbarTabHoverFill(dark: dark, increasedContrast: increasedContrast))
        }
    }
}

/// 顶部标签胶囊的右键菜单；与 TabDragButton 的 AppKit 菜单保持同组条目与启用条件。
private struct TabContextMenu: View {
    @Environment(Workspace.self) private var workspace
    let path: String

    var body: some View {
        Button("Close Tab") { workspace.closeTab(path) }
        Button("Close Other Tabs") { workspace.closeOtherTabs(keeping: path) }
            .disabled(workspace.tabs.count <= 1)
        Divider()
        Button("Close All Tabs") { workspace.closeAllTabs() }
    }
}

struct EditorView: View {
    @Environment(Workspace.self) private var workspace
    let insets: EdgeInsets

    var body: some View {
        let note = workspace.current
        let readable = note?.loading == false && note?.error == nil ? note : nil
        let path = readable?.path ?? ""
        let hasNotice = readable?.document.map { $0.issue != .none || $0.readOnlyReason != nil } ?? false
        VStack(spacing: 0) {
            if let document = readable?.document, hasNotice { DocumentNotice(document: document) }
            ZStack {
                if let document = readable?.document, document.reading {
                    ReadingText(document: document, path: readable?.path ?? "", vault: workspace.root ?? "",
                                fontSize: workspace.fontSize, service: workspace.diagrams, core: workspace.diagramCore,
                                openSource: { start, length in
                                    workspace.switchToEditing(document: document, anchor: start, selectionLength: length)
                                },
                                openSourceEntry: { start, length, viewportOffset, entryTarget in
                                    workspace.switchToEditing(
                                        document: document,
                                        anchor: start,
                                        selectionLength: length,
                                        viewportOffset: viewportOffset,
                                        entryTarget: entryTarget
                                    )
                                },
                                remember: { ordinal, nodes in
                                    if let path = readable?.path { workspace.rememberDiagram(note: path, block: ordinal, collapsed: nodes) }
                                },
                                onFocus: { workspace.enterFocus(block: $0) },
                                refreshToken: workspace.diagramRefreshToken,
                                knowledgeHandle: workspace.context?.handle,
                                knowledgeVersion: workspace.context?.knowledgeVersion ?? 0,
                                openLink: { workspace.openLink(source: path, target: $0, heading: $1) },
                                openResolvedLink: { workspace.openResolvedLink(path: $0, heading: $1) },
                                showTag: { workspace.showTag($0) },
                                bodyFont: workspace.bodyFont,
                                codeFont: workspace.codeFont)
                    .ignoresSafeArea(edges: hasNotice ? [] : .top)
                } else {
                NoteText(text: readable?.text ?? "", path: readable?.path ?? "", vault: workspace.root ?? "", fontSize: workspace.fontSize,
                         service: workspace.diagrams, core: workspace.diagramCore, document: readable?.document,
                         sourceMode: readable?.document?.sourceMode ?? false,
                         remember: { ordinal, nodes in
                             if let path = readable?.path { workspace.rememberDiagram(note: path, block: ordinal, collapsed: nodes) }
                         },
                         onFocus: { workspace.enterFocus(block: $0) },
                         refreshToken: workspace.diagramRefreshToken,
                         knowledgeHandle: workspace.context?.handle,
                         knowledgeVersion: workspace.context?.knowledgeVersion ?? 0,
                         knowledgeLocked: workspace.context?.knowledgeRewritePaths.contains(path) == true,
                         openLink: { workspace.openLink(source: path, target: $0, heading: $1) },
                         openResolvedLink: { workspace.openResolvedLink(path: $0, heading: $1) },
                         showTag: { workspace.showTag($0) },
                         bodyFont: workspace.bodyFont,
                         codeFont: workspace.codeFont)
                .ignoresSafeArea(edges: hasNotice ? [] : .top)
                .opacity(readable == nil ? 0 : 1)
                .allowsHitTesting(readable != nil)
                .accessibilityHidden(readable == nil)
                }
                if readable != nil && !hasNotice && workspace.focusSession == nil {
                    VStack(spacing: 0) {
                        SoftScrollEdgeTopOverlay(surfaceColor: Color(nsColor: .textBackgroundColor))
                        Spacer(minLength: 0)
                    }
                    .allowsHitTesting(false)
                }
                if workspace.root == nil && note == nil {
                    EmptyWorkspace()
                } else if let note {
                    if note.loading { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity) }
                    else if let error = note.error {
                        ContentUnavailableView("Unable to Read Note", systemImage: "doc.badge.ellipsis", description: Text(error))
                    }
                } else {
                    ContentUnavailableView("Select a note", systemImage: "doc.text", description: Text("Open a Markdown or Mermaid note from the file tree"))
                }
                if let session = workspace.focusSession {
                    FocusOverlay(session: session, core: workspace.diagramCore, fontSize: workspace.fontSize,
                                 revision: session.document.revision,
                                 refreshToken: workspace.diagramRefreshToken,
                                 onExit: { workspace.exitFocus() },
                                 onJump: { workspace.jumpFromFocus(range: $0) },
                                 onCollapse: { nodes in
                                     workspace.rememberDiagramNow(note: session.note, block: session.ordinal, collapsed: nodes)
                                     workspace.refreshDiagramBodies()
                                 },
                                 onPersist: { scale, x, y in
                                     workspace.rememberDiagramFocus(note: session.note, block: session.ordinal,
                                                                    scale: scale, x: x, y: y)
                                 },
                                 onOpenLink: { target, heading in
                                     workspace.openLinkFromFocus(session: session, target: target, heading: heading)
                                 })
                        .id(session.id)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            if let document = readable?.document,
               FormatToolbarPolicy.isVisible(
                   hasDocument: true,
                   isReading: document.reading,
                   isMarkdown: document.isMarkdown,
                   inFocusMode: workspace.focusSession != nil,
                   isUserEnabled: workspace.application?.showFormatToolbar ?? true
               ) {
                FormatToolbarView(
                    state: document.formatToolbarState,
                    isExternalLocked: workspace.context?.knowledgeRewritePaths.contains(path) == true
                ) { action in
                    _ = document.mountedTextView?.applyFormatAction(action)
                }
            }
            if let message = workspace.knowledgeMessage {
                Text(message).font(.callout).foregroundStyle(.secondary)
                    .padding(.horizontal, 12).padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.bar)
                    .accessibilityIdentifier("knowledge-message")
            }
        }
        .background(ContentFrameProbe(name: "editor-column"))
        .padding(.leading, insets.leading).padding(.trailing, insets.trailing)
        .padding(.bottom, insets.bottom).padding(.top, insets.top)
    }
}

struct DocumentNotice: View {
    let document: NoteDocument
    var closeLabel: String?
    var onCloseMissing: (() -> Void)?

    var body: some View {
        if document.issue != .none || document.readOnlyReason != nil {
            VStack(alignment: .leading, spacing: 6) {
                Text(L10n.documentMessage(issue: document.issue, readOnlyReason: document.readOnlyReason, raw: document.message))
                    .foregroundStyle(.secondary).textSelection(.enabled)
                HStack(spacing: 16) {
                    switch document.issue {
                    case .conflict:
                        Button("Use Disk Version") { Task { await document.useDisk() } }
                        Button("Keep Mine") { Task { await document.saveNow(.keepMine) } }
                        Button("Save Conflict Copy") { Task { await document.saveNow(.conflictCopy) } }
                    case .missing:
                        Button("Save to Original Path") { Task { await document.saveNow(.recreate) } }
                        if let onCloseMissing {
                            Button(closeLabel ?? L10n.string("Close Window")) { onCloseMissing() }
                        } else {
                            CloseMissingNote()
                        }
                    case .recovery:
                        Button("Restore") { Task { await document.recover(true) } }.disabled(document.readOnlyReason != nil)
                        Button("Discard") { Task { await document.recover(false) } }
                    case .saveFailed:
                        Button("Retry Save") { Task { await document.saveNow() } }
                    case .none: EmptyView()
                    }
                }.buttonStyle(.link).disabled(document.marked)
            }
            .font(.callout).frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 30).padding(.vertical, 10)
        }
    }
}

private struct CloseMissingNote: View {
    @Environment(Workspace.self) private var workspace
    var body: some View { Button("Close Tab") { workspace.closeTab() } }
}

enum WelcomeRecentFoldersPolicy {
    nonisolated static let displayLimit = 6

    nonisolated static func displayed<T>(_ recent: [T]) -> [T] {
        Array(recent.prefix(displayLimit))
    }
}

private struct EmptyWorkspace: View {
    @Environment(Workspace.self) private var workspace
    var body: some View {
        let visibleRecent = WelcomeRecentFoldersPolicy.displayed(workspace.recent)
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 8) {
                Text("Hortus").font(.largeTitle.weight(.semibold))
                Text("Open a folder to start reading.").foregroundStyle(.secondary)
            }
            Button("Open Folder…") { workspace.chooseFolder() }
                .buttonStyle(.borderedProminent).controlSize(.large)
                .disabled(workspace.opening)
            if !visibleRecent.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Recent").font(.callout.weight(.medium)).foregroundStyle(.secondary)
                    ForEach(visibleRecent) { recent in
                        Button { Task { await workspace.openFolder(recent.path) } } label: {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(URL(fileURLWithPath: recent.path).lastPathComponent)
                                Text(recent.path).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                            }.contentShape(Rectangle())
                        }.buttonStyle(.plain)
                    }
                }
            }
        }
        .frame(maxWidth: 460, alignment: .leading)
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
