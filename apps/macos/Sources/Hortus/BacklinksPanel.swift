import SwiftUI
import HortusCore

struct BacklinksPanel: View {
    var isTopGroup = true
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var entries: [BacklinkInfo] = []

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let path = workspace.current?.path
        let version = workspace.context?.knowledgeVersion
        Group {
            if entries.isEmpty {
                Text(L10n.string(path == nil ? "Open a note to see its backlinks" : "No backlinks"))
                    .font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 8) {
                        let groups = Dictionary(grouping: entries, by: \.source)
                        ForEach(groups.keys.sorted(), id: \.self) { source in
                            let groupEntries = groups[source] ?? []
                            let cardShape = RoundedRectangle(cornerRadius: ChromeMetrics.groupCardRadius, style: .continuous)
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 5) {
                                    Image(systemName: "doc.text")
                                        .font(.system(size: 10.5))
                                        .foregroundStyle(.secondary)
                                    Text(source)
                                        .font(.caption.weight(.semibold))
                                        .lineLimit(1).truncationMode(.middle)
                                        .help(source)
                                        .accessibilityAddTraits(.isHeader)
                                    Spacer(minLength: 4)
                                    Text(groupEntries.count, format: .number)
                                        .font(.caption2.weight(.medium).monospacedDigit())
                                        .foregroundStyle(.secondary)
                                        .padding(.horizontal, 5.5).padding(.vertical, 1)
                                        .background(ChromePalette.badgeFill(increasedContrast: increased), in: .capsule)
                                }
                                .padding(.horizontal, 6)
                                .padding(.top, 2)
                                ForEach(groupEntries, id: \.startUtf16) { entry in
                                    Button {
                                        workspace.openBacklink(entry)
                                    } label: {
                                        ChromeInteractiveRow { _ in
                                            HStack(alignment: .firstTextBaseline, spacing: 6) {
                                                Text(entry.line, format: .number)
                                                    .font(.caption2.weight(.medium).monospacedDigit())
                                                    .foregroundStyle(.secondary)
                                                    .padding(.horizontal, 5).padding(.vertical, 1)
                                                    .frame(minWidth: 24)
                                                    .background(ChromePalette.badgeFill(increasedContrast: increased),
                                                                in: .rect(cornerRadius: 4, style: .continuous))
                                                if entry.inDiagram {
                                                    Image(systemName: "point.3.connected.trianglepath.dotted")
                                                        .font(.caption2)
                                                        .foregroundStyle(.secondary)
                                                        .help(L10n.string("Mermaid diagram"))
                                                        .accessibilityLabel(L10n.string("Mermaid diagram"))
                                                }
                                                if entry.embed {
                                                    Image(systemName: "arrow.down.right.square")
                                                        .font(.caption2)
                                                        .foregroundStyle(.secondary)
                                                        .help(L10n.string("Embedded link"))
                                                        .accessibilityLabel(L10n.string("Embedded link"))
                                                }
                                                Text(entry.context)
                                                    .font(.caption)
                                                    .lineLimit(2)
                                                    .multilineTextAlignment(.leading)
                                                Spacer(minLength: 0)
                                            }
                                            .padding(.horizontal, 6).padding(.vertical, 5)
                                        }
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityIdentifier("backlink-\(entry.source)-\(entry.line)")
                                    .help(L10n.string("Line %lld", Int64(entry.line)) + " · " + entry.context)
                                    #if DEBUG
                                    .background {
                                        if KnowledgeUIInspection.requested {
                                            ContentFrameProbe(name: "backlink-\(entry.source)-\(entry.line)")
                                        }
                                    }
                                    #endif
                                }
                            }
                            .padding(6)
                            .background(ChromePalette.groupCardFill(dark: dark, increasedContrast: increased), in: cardShape)
                            .overlay {
                                cardShape.strokeBorder(
                                    ChromePalette.groupCardBorder(dark: dark, increasedContrast: increased),
                                    lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: increased)
                                )
                            }
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.top, 4)
                    .padding(.bottom, 10)
                }
                .sidebarScrollEdges(isTopGroup: isTopGroup)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            Text(L10n.string("Backlinks (%lld)", Int64(entries.count)))
                .font(.caption.weight(.medium))
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .padding(.top, 6)
                .padding(.bottom, 4)
                .accessibilityAddTraits(.isHeader)
                .modifier(SidebarPanelHeaderMenu())
        }
        .task(id: Query(path: path, version: version, context: workspace.context.map(ObjectIdentifier.init))) {
            guard let path, let handle = workspace.context?.handle else { entries = []; return }
            let found = await Task.detached { handle.backlinks(path: path) }.value
            guard !Task.isCancelled else { return }
            entries = found
        }
        .onChange(of: path) { entries = [] }
    }

    private struct Query: Equatable {
        let path: String?
        let version: Int?
        let context: ObjectIdentifier?
    }
}
