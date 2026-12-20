import SwiftUI
import HortusCore
import HortusApple

struct TagsPanel: View {
    var isTopGroup = true
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var rows: [TagPanelRow] = []
    @State private var notes: [String] = []
    @FocusState private var filterFocused: Bool

    var body: some View {
        @Bindable var workspace = workspace
        let increased = contrast == .increased
        let query = workspace.tagFilter.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "#"))
        let visible = rows.filter { query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) }
        let selected = workspace.selectedTag
        VStack(alignment: .leading, spacing: 8) {
            if visible.isEmpty {
                Text(L10n.string("No matching tags"))
                    .font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(visible) { row in
                            let isSelected = selected == row.id
                            Button { workspace.selectedTag = row.id } label: {
                                ChromeInteractiveRow(selected: isSelected, cornerRadius: ChromeMetrics.sidebarRowRadius) { _ in
                                    HStack(spacing: 6) {
                                        Text("#" + row.name)
                                            .font(.callout.weight(isSelected ? .medium : .regular))
                                            .foregroundStyle(isSelected ? AnyShapeStyle(.tint) : AnyShapeStyle(.primary))
                                            .lineLimit(1).truncationMode(.middle)
                                        Spacer(minLength: 4)
                                        Text(row.count, format: .number)
                                            .font(.caption2.weight(.medium).monospacedDigit())
                                            .foregroundStyle(.secondary)
                                            .padding(.horizontal, 6).padding(.vertical, 1.5)
                                            .background(ChromePalette.badgeFill(increasedContrast: increased), in: .capsule)
                                    }
                                    .padding(.leading, CGFloat(min(row.depth, 5)) * 10 + 10)
                                    .padding(.trailing, 8).padding(.vertical, 5)
                                }
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("tag-" + row.id)
                            .accessibilityAddTraits(isSelected ? .isSelected : [])
                            .help("#" + row.name)
                            #if DEBUG
                            .background {
                                if KnowledgeUIInspection.requested {
                                    ContentFrameProbe(name: "tag-" + row.id)
                                }
                            }
                            #endif
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.top, 4)
                    .padding(.bottom, 8)
                }
                .sidebarScrollEdges(isTopGroup: isTopGroup)
                .frame(minHeight: 45)
            }
            if let selected {
                VStack(alignment: .leading, spacing: 6) {
                    Rectangle()
                        .fill(ChromePalette.subtleDivider(increasedContrast: increased))
                        .frame(height: 1)
                        .padding(.horizontal, 10)
                    HStack(spacing: 6) {
                        Text("#" + selected).lineLimit(1).truncationMode(.middle)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                            .accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 4)
                        Button { workspace.selectedTag = nil } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.system(size: 13))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                        .help(L10n.string("Clear selected tag"))
                        .accessibilityLabel(L10n.string("Clear selected tag"))
                    }
                    .padding(.horizontal, 12)
                    ScrollView {
                        VStack(alignment: .leading, spacing: 2) {
                            ForEach(notes, id: \.self) { path in
                                Button { workspace.openNote(path, savePrevious: false) } label: {
                                    ChromeInteractiveRow { hovered in
                                        Label(path, systemImage: "doc.text")
                                            .foregroundStyle(hovered ? .primary : .secondary)
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                            .frame(maxWidth: .infinity, alignment: .leading)
                                            .padding(.horizontal, 8).padding(.vertical, 5)
                                    }
                                }
                                .buttonStyle(.plain).help(path)
                                .accessibilityIdentifier("tag-note-" + path)
                                #if DEBUG
                                .background {
                                    if KnowledgeUIInspection.requested {
                                        ContentFrameProbe(name: "tag-note-" + path)
                                    }
                                }
                                #endif
                            }
                        }
                        .padding(.horizontal, 8)
                        .padding(.bottom, 8)
                    }
                    .sidebarScrollEdges(isTopGroup: isTopGroup)
                    .frame(minHeight: 30)
                }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            ChromeInputSlot(focused: filterFocused) {
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.secondary)
                    TextField(L10n.string("Filter tags"), text: $workspace.tagFilter)
                        .textFieldStyle(.plain)
                        .focusEffectDisabled()
                        .focused($filterFocused)
                        .font(.callout)
                    if !workspace.tagFilter.isEmpty {
                        Button {
                            workspace.tagFilter = ""
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.system(size: 12))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                        .help(L10n.string("Clear filter"))
                        .accessibilityLabel(L10n.string("Clear filter"))
                    }
                }
            }
            .padding(.horizontal, 10)
            .padding(.top, 6)
            .padding(.bottom, 6)
        }
        .font(.callout)
        .task(id: Query(tag: selected, version: workspace.context?.knowledgeVersion,
                        context: workspace.context.map(ObjectIdentifier.init))) {
            guard let handle = workspace.context?.handle else { rows = []; notes = []; return }
            let (updated, matching) = await Task.detached {
                (TagPanelRow.rows(handle.tags()), selected.map { handle.notesWithTag(tag: $0) } ?? [])
            }.value
            guard !Task.isCancelled else { return }
            rows = updated
            notes = matching
        }
        .onChange(of: selected) { notes = [] }
    }

    private struct Query: Equatable {
        let tag: String?
        let version: Int?
        let context: ObjectIdentifier?
    }
}
