import HortusCore
import SwiftUI

/// 文件夹模式与轻量模式共用的单文大纲标题列表。
struct OutlineHeadingList: View {
    let document: NoteDocument
    var isTopGroup = true
    let onSelect: (DocumentHeading) -> Void

    var body: some View {
        if document.headings.isEmpty {
            Text("No headings").font(.callout).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        ForEach(document.headings, id: \.start) { heading in
                            let active = document.activeHeadingStart == Int(heading.start)
                            Button {
                                document.activeHeadingStart = Int(heading.start)
                                onSelect(heading)
                            } label: {
                                ChromeInteractiveRow(selected: active, cornerRadius: ChromeMetrics.sidebarRowRadius) { hovered in
                                    Text(verbatim: heading.title)
                                        .font(.callout.weight(active ? .semibold : (heading.level <= 2 ? .medium : .regular)))
                                        .foregroundStyle(
                                            active
                                                ? AnyShapeStyle(.tint)
                                                : (hovered || heading.level <= 2 ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                                        )
                                        .lineLimit(1).truncationMode(.tail)
                                        .padding(.leading, CGFloat(heading.level - 1) * 12 + 10)
                                        .padding(.trailing, 10)
                                        .padding(.vertical, 5)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                            }
                            .buttonStyle(.plain)
                            .id(Int(heading.start))
                            .accessibilityLabel(L10n.string("Heading level %1$@, %2$@", String(heading.level), heading.title))
                            .accessibilityAddTraits(active ? .isSelected : [])
                        }
                    }.padding(.horizontal, 8).padding(.vertical, 8)
                        .onAppear { document.outlineDisplayedAt = ProcessInfo.processInfo.systemUptime }
                }
                .sidebarScrollEdges(isTopGroup: isTopGroup)
                .onChange(of: document.activeHeadingStart) { _, start in
                    guard let start else { return }
                    withAnimation(.easeInOut(duration: 0.18)) {
                        proxy.scrollTo(start, anchor: .center)
                    }
                }
            }
        }
    }
}

struct OutlinePanel: View {
    var isTopGroup = true
    @Environment(Workspace.self) private var workspace

    var body: some View {
        if let document = workspace.current?.document {
            OutlineHeadingList(document: document, isTopGroup: isTopGroup) { heading in
                workspace.revealHeading(heading, path: workspace.current?.path)
            }
        } else {
            Text("No note open").font(.callout).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
