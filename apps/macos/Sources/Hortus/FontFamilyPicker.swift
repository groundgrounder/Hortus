import AppKit
import SwiftUI

/// 字体族搜索筛选纯函数：大小写不敏感匹配规范英文族名与系统本地化族名。
enum FontFamilyFilter {
    static func filter(
        families: [String],
        query: String,
        localizedNames: [String: String] = [:]
    ) -> [String] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return families }
        return families.filter { family in
            if family.localizedCaseInsensitiveContains(trimmed) { return true }
            if let localized = localizedNames[family],
               localized.localizedCaseInsensitiveContains(trimmed) {
                return true
            }
            return false
        }
    }
}

/// 原生 macOS 可搜索字体选择器：触发器点击展开 `.popover`，顶部即时筛选，
/// 首项固定为系统默认，未安装或非等宽配置原样保留显示，300+ 字体零卡顿。
struct FontFamilyPicker: View {
    let label: String
    @Binding var selection: String?
    let families: [String]
    let localizedNames: [String: String]
    let defaultLabel: String
    let availability: FontAvailability
    let loading: Bool
    var accessibilityIdentifier: String = "font-family-picker"
    var externalPresented: Binding<Bool>? = nil

    @State private var internalPresented = false
    @State private var query = ""
    @State private var triggerHovered = false
    @FocusState private var searchFocused: Bool

    private var isPresentedBinding: Binding<Bool> {
        externalPresented ?? $internalPresented
    }

    private var normalizedSelection: String? {
        guard let selection else { return nil }
        let trimmed = selection.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private var currentTitle: String {
        guard let current = normalizedSelection else { return defaultLabel }
        switch availability {
        case .systemDefault:
            return defaultLabel
        case .installed:
            return displayTitle(for: current)
        case .notInstalled:
            return L10n.string("%@ (not installed)", current)
        case .notMonospaced:
            return L10n.string("%@ (not monospaced)", current)
        }
    }

    private func displayTitle(for family: String) -> String {
        if let exact = localizedNames[family], !exact.isEmpty {
            return exact
        }
        if let matched = families.first(where: { $0.caseInsensitiveCompare(family) == .orderedSame }),
           let localized = localizedNames[matched], !localized.isEmpty {
            return localized
        }
        return family
    }

    private func isSelected(_ family: String) -> Bool {
        guard let current = normalizedSelection else { return false }
        return current.caseInsensitiveCompare(family) == .orderedSame
    }

    var body: some View {
        LabeledContent(label) {
            Button {
                isPresentedBinding.wrappedValue.toggle()
            } label: {
                HStack(spacing: 6) {
                    Text(currentTitle)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .foregroundStyle(.primary)
                    Spacer(minLength: 4)
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .frame(minWidth: 220, maxWidth: 280, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(triggerHovered
                              ? Color.primary.opacity(0.06)
                              : Color(nsColor: .controlBackgroundColor))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(Color.primary.opacity(0.15), lineWidth: 0.5)
                )
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .onHover { triggerHovered = $0 }
            .accessibilityLabel(label)
            .accessibilityValue(currentTitle)
            .accessibilityIdentifier(accessibilityIdentifier)
            .popover(isPresented: isPresentedBinding, arrowEdge: .bottom) {
                popoverContent
            }
        }
    }

    private var popoverContent: some View {
        let trimmedQuery = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let filtered = FontFamilyFilter.filter(
            families: families,
            query: query,
            localizedNames: localizedNames
        )
        let showDefault = trimmedQuery.isEmpty
            || defaultLabel.localizedCaseInsensitiveContains(trimmedQuery)
        let retainedInvalid: String? = {
            guard let current = normalizedSelection,
                  availability == .notInstalled || availability == .notMonospaced else { return nil }
            guard trimmedQuery.isEmpty || current.localizedCaseInsensitiveContains(trimmedQuery) else {
                return nil
            }
            return current
        }()

        return VStack(spacing: 0) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                TextField("", text: $query, prompt: Text(L10n.string("Search fonts")))
                    .labelsHidden()
                    .multilineTextAlignment(.leading)
                    .textFieldStyle(.plain)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .focused($searchFocused)
                    .accessibilityLabel(L10n.string("Search fonts"))
                    .accessibilityIdentifier("\(accessibilityIdentifier)-search")
                if !query.isEmpty {
                    Button {
                        query = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(Color.primary.opacity(0.06))
            )
            .padding(10)

            Divider()

            if loading && families.isEmpty {
                VStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(L10n.string("Reading installed fonts…"))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if !showDefault && retainedInvalid == nil && filtered.isEmpty {
                Text(L10n.string("No matching fonts"))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .accessibilityIdentifier("\(accessibilityIdentifier)-empty")
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        if showDefault {
                            FontPickerRow(
                                title: defaultLabel,
                                subtitle: nil,
                                selected: normalizedSelection == nil
                            ) {
                                selection = nil
                                isPresentedBinding.wrappedValue = false
                            }
                        }
                        if let retainedInvalid {
                            let labelText = availability == .notMonospaced
                                ? L10n.string("%@ (not monospaced)", retainedInvalid)
                                : L10n.string("%@ (not installed)", retainedInvalid)
                            FontPickerRow(
                                title: labelText,
                                subtitle: nil,
                                selected: true,
                                muted: true
                            ) {
                                isPresentedBinding.wrappedValue = false
                            }
                        }
                        if (showDefault || retainedInvalid != nil) && !filtered.isEmpty {
                            Divider().padding(.vertical, 4)
                        }
                        ForEach(filtered, id: \.self) { family in
                            let localized = localizedNames[family] ?? family
                            let subtitle = localized != family ? family : nil
                            FontPickerRow(
                                title: localized,
                                subtitle: subtitle,
                                selected: isSelected(family)
                            ) {
                                selection = family
                                isPresentedBinding.wrappedValue = false
                            }
                        }
                    }
                    .padding(6)
                }
            }
        }
        .frame(width: 300, height: 340)
        .onAppear {
            query = ""
            searchFocused = true
        }
        .onExitCommand {
            isPresentedBinding.wrappedValue = false
        }
    }
}

private struct FontPickerRow: View {
    let title: String
    let subtitle: String?
    let selected: Bool
    var muted: Bool = false
    let action: () -> Void

    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: "checkmark")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(Color.accentColor)
                    .frame(width: 12)
                    .opacity(selected ? 1 : 0)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(.body)
                        .foregroundStyle(muted ? .secondary : .primary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    if let subtitle {
                        Text(subtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                }
                Spacer(minLength: 4)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 5, style: .continuous)
                    .fill(hovered
                          ? Color.accentColor.opacity(0.14)
                          : (selected ? Color.primary.opacity(0.05) : .clear))
            )
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
    }
}

/// 克制的单行字体实时样本预览，直接以当前实际解析字体渲染。
struct FontSamplePreview: View {
    let text: String
    let font: Font

    var body: some View {
        Text(text)
            .font(font)
            .foregroundStyle(.primary)
            .lineLimit(1)
            .truncationMode(.tail)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(Color.primary.opacity(0.035))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.5)
            )
    }
}
