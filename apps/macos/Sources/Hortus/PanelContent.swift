import SwiftUI

struct PanelContent: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorSchemeContrast) private var contrast
    let tool: ToolID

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
            VStack(spacing: 10) {
                Image(systemName: "sparkles").font(.title2).foregroundStyle(.tertiary)
                Text(L10n.string("Agent"))
                    .font(.callout).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .terminal(let id):
            if let tab = workspace.terminals.tab(id) {
                TerminalPanel(tab: tab, fontSize: workspace.fontSize)
            } else {
                terminalEmptyState
            }
        }
    }

    private var files: some View {
        Group {
            if workspace.root != nil {
                VStack(spacing: 0) {
                    HStack(spacing: 2) {
                        Text(URL(fileURLWithPath: workspace.root!).lastPathComponent)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer(minLength: 4)
                        ChromeIconButton(
                            systemImage: "square.and.pencil",
                            help: L10n.string("New Note")
                        ) {
                            workspace.requestNewNote()
                        }
                        ChromeIconButton(
                            systemImage: "folder.badge.plus",
                            help: L10n.string("New Folder")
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
                    .padding(.top, 5)
                    .padding(.bottom, 5)
                    Rectangle()
                        .fill(ChromePalette.subtleDivider(increasedContrast: contrast == .increased))
                        .frame(height: ChromeMetrics.hairlineBorderWidth(increasedContrast: contrast == .increased))
                        .padding(.horizontal, 10)
                    FileTree()
                        .overlay {
                            if workspace.entries.isEmpty && !workspace.scanning {
                                Text("No Markdown notes").font(.callout).foregroundStyle(.secondary)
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
