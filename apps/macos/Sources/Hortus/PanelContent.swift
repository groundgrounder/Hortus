import SwiftUI

struct PanelContent: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var fileTreeScrollOffset: CGFloat = 0
    let tool: ToolID
    var isInPrimarySidebar: Bool = false

    var body: some View {
        switch tool {
        case .tool(.files):
            files
        case .tool(.search):
            SearchPanel()
        case .tool(.tags):
            TagsPanel()
        case .tool(.backlinks):
            BacklinksPanel()
        case .tool(.outline):
            OutlinePanel()
        case .tool(.changes):
            ChangesPanel()
        case .tool(.agent):
            AgentPanelView(model: workspace.agentPanel)
        case .terminal(let id):
            if let tab = workspace.terminals.tab(id) {
                TerminalPanel(tab: tab, fontSize: workspace.fontSize, isInPrimarySidebar: isInPrimarySidebar)
            } else {
                terminalEmptyState
            }
        }
    }

    private var files: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let headerHeight: CGFloat = 30
        return Group {
            if let root = workspace.root {
                if isInPrimarySidebar {
                    ZStack(alignment: .top) {
                        FileTree(topInset: headerHeight + 2) { offset in
                            if abs(fileTreeScrollOffset - offset) > 0.25 {
                                fileTreeScrollOffset = offset
                            }
                        }
                        .ignoresSafeArea(edges: .top)
                        .overlay {
                            if workspace.entries.isEmpty && !workspace.scanning {
                                Text("No Markdown notes").font(.callout).foregroundStyle(.secondary)
                            }
                        }

                        // 轻量库名与新建按钮行随列表同步向上滑出并淡出，滚动时绝不与穿过顶栏的文件名重叠。
                        fileTreeHeader(root: root, height: headerHeight)
                            .offset(y: -fileTreeScrollOffset)
                            .opacity(max(0, 1.0 - Double(fileTreeScrollOffset) / 22.0))
                            .allowsHitTesting(fileTreeScrollOffset < 10)

                        // 柔边顶部淡出蒙层：仅在顶栏区域柔化滚入顶栏背后的文件树行，保留 .sidebar 原生透底层次。
                        SoftScrollEdgeTopOverlay(
                            surfaceColor: ChromePalette.sidebarSurface(dark: dark, increasedContrast: increased),
                            extraHeight: 16,
                            surfaceOpacityTop: increased ? 0.90 : 0.44,
                            surfaceOpacityMid: increased ? 0.58 : 0.22
                        )
                    }
                    .onChange(of: root) { _, _ in
                        fileTreeScrollOffset = 0
                    }
                } else {
                    VStack(spacing: 0) {
                        fileTreeHeader(root: root, height: headerHeight)
                        FileTree(topInset: 0)
                            .overlay {
                                if workspace.entries.isEmpty && !workspace.scanning {
                                    Text("No Markdown notes").font(.callout).foregroundStyle(.secondary)
                                }
                            }
                    }
                }
            } else {
                VStack(spacing: 12) {
                    Image(systemName: "folder").font(.title).foregroundStyle(.tertiary)
                    Button("Open Folder…") { workspace.chooseFolder() }
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private func fileTreeHeader(root: String, height: CGFloat) -> some View {
        HStack(spacing: 2) {
            Text(URL(fileURLWithPath: root).lastPathComponent)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 4)
            ChromeIconButton(
                systemImage: "square.and.pencil",
                help: L10n.string("New Note"),
                size: 22,
                iconSize: 12
            ) {
                workspace.requestNewNote()
            }
            ChromeIconButton(
                systemImage: "folder.badge.plus",
                help: L10n.string("New Folder"),
                size: 22,
                iconSize: 12
            ) {
                workspace.requestNewFolder()
            }
            if workspace.scanning {
                ProgressView()
                    .controlSize(.mini)
                    .padding(.leading, 2)
                    .accessibilityLabel(L10n.string("Scanning folder"))
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .frame(height: height)
    }

    private var terminalEmptyState: some View {
        VStack(spacing: 10) {
            Image(systemName: "terminal").font(.title2).foregroundStyle(.tertiary)
            Text(L10n.string("Open a folder to use the terminal"))
                .font(.callout).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(L10n.string("Open a folder to use the terminal"))
    }
}
