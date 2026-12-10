import AppKit
import SwiftUI

struct EditorTabs: View {
    @Environment(Workspace.self) private var workspace

    var maximumWidth: CGFloat
    @State private var contentWidth: CGFloat = 100

    var body: some View {
        if !workspace.tabs.isEmpty {
            ScrollViewReader { proxy in
                ScrollView(.horizontal) {
                    tabContent
                        .fixedSize()
                        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { contentWidth = $0 }
                }
                .scrollIndicators(.hidden)
                .frame(width: min(contentWidth, maximumWidth))
                .fixedSize(horizontal: false, vertical: true)
                .onAppear {
                    if let path = workspace.selected { proxy.scrollTo(path, anchor: .trailing) }
                }
                .onChange(of: workspace.selected) { _, path in
                    if let path { proxy.scrollTo(path, anchor: .trailing) }
                }
                .onChange(of: maximumWidth) { _, _ in
                    if let path = workspace.selected { proxy.scrollTo(path, anchor: .trailing) }
                }
                .onChange(of: contentWidth) { _, _ in
                    if let path = workspace.selected { proxy.scrollTo(path, anchor: .trailing) }
                }
            }
        }
    }

    private var tabContent: some View {
        HStack(spacing: 2) {
            ForEach(workspace.tabs) { tab in
                HStack(spacing: 7) {
                    TabDragButton(workspace: workspace, path: tab.path, title: tab.title, selected: tab.path == workspace.selected)
                    .fixedSize()
                    .accessibilityLabel(L10n.string("Open note %@", tab.title))
                    .accessibilityAddTraits(tab.path == workspace.selected ? .isSelected : [])
                    Button { workspace.closeTab(tab.path) } label: {
                        Image(systemName: "xmark").font(.system(size: 9, weight: .medium)).foregroundStyle(.secondary)
                    }
                .buttonStyle(.plain).accessibilityLabel(L10n.string("Close %@", tab.title))
                }
                .padding(.horizontal, 10).padding(.vertical, 6)
                .background(tab.path == workspace.selected ? AnyShapeStyle(.quaternary) : AnyShapeStyle(.clear), in: .capsule)
                .contextMenu { TabContextMenu(path: tab.path) }
                .help(tab.path)
                .id(tab.path)
            }
        }.padding(4)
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
        VStack(spacing: 0) {
            if let document = readable?.document { DocumentNotice(document: document) }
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
                                showTag: { workspace.showTag($0) })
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
                         showTag: { workspace.showTag($0) })
                .opacity(readable == nil ? 0 : 1)
                .allowsHitTesting(readable != nil)
                .accessibilityHidden(readable == nil)
                }
                if workspace.root == nil {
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

private struct DocumentNotice: View {
    let document: NoteDocument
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
                        CloseMissingNote()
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

private struct EmptyWorkspace: View {
    @Environment(Workspace.self) private var workspace
    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 8) {
                Text("Hortus").font(.largeTitle.weight(.semibold))
                Text("Open a folder to start reading.").foregroundStyle(.secondary)
            }
            Button("Open Folder…") { workspace.chooseFolder() }
                .buttonStyle(.borderedProminent).controlSize(.large)
                .disabled(workspace.opening)
            if !workspace.recent.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Recent").font(.callout.weight(.medium)).foregroundStyle(.secondary)
                    ForEach(workspace.recent) { recent in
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
