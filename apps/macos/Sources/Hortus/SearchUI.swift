import AppKit
import SwiftUI
import HortusCore

struct SearchInput: NSViewRepresentable {
    let placeholder: String
    let text: String
    var fontSize: CGFloat = 15
    var focusOnAppear = false
    var focusRequest = 0
    var onFocusChange: ((Bool) -> Void)? = nil
    let onChange: (String, Bool) -> Void
    let onMove: (Int) -> Void
    let onSubmit: () -> Void
    let onDismiss: () -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(onChange: onChange, onFocusChange: onFocusChange)
    }

    func makeNSView(context: Context) -> NativeSearchField {
        let field = NativeSearchField()
        field.placeholderString = L10n.string(placeholder)
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = .systemFont(ofSize: fontSize)
        field.focusOnAppear = focusOnAppear
        field.focusRequest = focusRequest
        field.delegate = context.coordinator
        field.onFocusChange = onFocusChange
        field.onMove = onMove
        field.onSubmit = onSubmit
        field.onDismiss = onDismiss
        return field
    }

    func updateNSView(_ field: NativeSearchField, context: Context) {
        // 组合期间 field editor 持有 marked text；写回控件字符串会取消候选。
        let marked = (field.currentEditor() as? NSTextView)?.hasMarkedText() ?? false
        if !marked, field.stringValue != text { field.stringValue = text }
        field.placeholderString = L10n.string(placeholder)
        if field.font?.pointSize != fontSize {
            field.font = .systemFont(ofSize: fontSize)
        }
        field.focusRingType = .none
        field.focusOnAppear = focusOnAppear
        field.focusRequest = focusRequest
        field.onFocusChange = onFocusChange
        field.onMove = onMove
        field.onSubmit = onSubmit
        field.onDismiss = onDismiss
        context.coordinator.onChange = onChange
        context.coordinator.onFocusChange = onFocusChange
    }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        var onChange: (String, Bool) -> Void
        var onFocusChange: ((Bool) -> Void)?

        init(onChange: @escaping (String, Bool) -> Void, onFocusChange: ((Bool) -> Void)?) {
            self.onChange = onChange
            self.onFocusChange = onFocusChange
        }

        func controlTextDidBeginEditing(_ notification: Notification) {
            onFocusChange?(true)
        }

        func controlTextDidEndEditing(_ notification: Notification) {
            onFocusChange?(false)
        }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NativeSearchField else { return }
            let marked = (field.currentEditor() as? NSTextView)?.hasMarkedText() ?? false
            onChange(field.stringValue, marked)
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
            guard let field = control as? NativeSearchField, !textView.hasMarkedText() else { return false }
            switch commandSelector {
            case #selector(NSResponder.moveDown(_:)):
                field.onMove(1)
                return true
            case #selector(NSResponder.moveUp(_:)):
                field.onMove(-1)
                return true
            case #selector(NSResponder.insertNewline(_:)):
                field.onSubmit()
                return true
            case #selector(NSResponder.cancelOperation(_:)):
                field.onDismiss()
                return true
            default:
                return false
            }
        }
    }
}

final class NativeSearchField: NSTextField {
    var focusOnAppear = false
    var focusRequest = 0 {
        didSet {
            guard focusRequest != oldValue else { return }
            pendingFocus = true
            requestFocus()
        }
    }
    private var pendingFocus = false
    var onFocusChange: ((Bool) -> Void)?
    var onMove: (Int) -> Void = { _ in }
    var onSubmit: () -> Void = {}
    var onDismiss: () -> Void = {}

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        focusRingType = .none
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        focusRingType = .none
    }

    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted { onFocusChange?(true) }
        return accepted
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        focusRingType = .none
        if focusOnAppear { pendingFocus = true }
        requestFocus()
    }

    private func requestFocus() {
        guard pendingFocus, window != nil else { return }
        pendingFocus = false
        DispatchQueue.main.async { [weak self] in
            guard let self, let window = self.window else { return }
            window.makeFirstResponder(self)
        }
    }
}

struct SearchPanel: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var inputFocused = false
    var isTopGroup = true

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        Group {
            if workspace.searchLoading {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if workspace.searchQuery.isEmpty {
                Text(L10n.string("Search notes"))
                    .font(.callout).foregroundStyle(.tertiary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if workspace.searchResults.isEmpty {
                Text(L10n.string("No matching notes"))
                    .font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(workspace.searchResults.indices), id: \.self) { resultIndex in
                            let result = workspace.searchResults[resultIndex]
                            let cardShape = RoundedRectangle(cornerRadius: ChromeMetrics.groupCardRadius, style: .continuous)
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 6) {
                                    Image(systemName: HortusFile.symbolName(forPath: result.path, isDirectory: false))
                                        .font(.system(size: 11))
                                        .foregroundStyle(.secondary)
                                    Text(result.title)
                                        .font(.callout.weight(.semibold))
                                        .foregroundStyle(.primary)
                                        .lineLimit(1)
                                    Spacer(minLength: 4)
                                    Text(verbatim: "\(result.count)")
                                        .font(.caption2.weight(.medium).monospacedDigit())
                                        .foregroundStyle(.secondary)
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 1.5)
                                        .background(ChromePalette.badgeFill(increasedContrast: increased), in: .capsule)
                                }
                                .padding(.horizontal, 6)
                                .padding(.top, 2)
                                Text(result.path)
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .padding(.horizontal, 6)
                                    .padding(.bottom, 2)
                                ForEach(result.matches.indices, id: \.self) { matchIndex in
                                    let match = result.matches[matchIndex]
                                    Button {
                                        workspace.openSearchResult(path: result.path, start: Int(match.start), length: Int(match.length))
                                    } label: {
                                        ChromeInteractiveRow { _ in
                                            Text(highlighted(match))
                                                .font(.callout)
                                                .lineLimit(2)
                                                .multilineTextAlignment(.leading)
                                                .frame(maxWidth: .infinity, alignment: .leading)
                                                .padding(.horizontal, 7)
                                                .padding(.vertical, 5)
                                        }
                                    }
                                    .buttonStyle(.plain)
                                    .help(L10n.string("Open matching text"))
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
                .scrollEdgeEffectStyle(.soft, for: .vertical)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            ChromeInputSlot(focused: inputFocused) {
                HStack(spacing: 7) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(.secondary)
                    SearchInput(
                        placeholder: "Search notes",
                        text: workspace.searchQuery,
                        fontSize: 13.5,
                        focusRequest: workspace.searchFocusRequest,
                        onFocusChange: { inputFocused = $0 }
                    ) { query, marked in
                        workspace.updateSearch(query: query, marked: marked)
                    } onMove: { _ in } onSubmit: {} onDismiss: {}
                    if !workspace.searchQuery.isEmpty {
                        Button {
                            workspace.updateSearch(query: "", marked: false)
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.system(size: 12.5))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                        .help(L10n.string("Clear search"))
                        .accessibilityLabel(L10n.string("Clear search"))
                    }
                }
            }
            .padding(.horizontal, 10)
            .padding(.top, 6)
            .padding(.bottom, 6)
            .modifier(SidebarPanelHeaderMenu())
            .background {
                if isTopGroup {
                    Rectangle()
                        .fill(increased ? AnyShapeStyle(Color(nsColor: .windowBackgroundColor)) : AnyShapeStyle(.regularMaterial))
                        .padding(.bottom, -14)
                        .ignoresSafeArea(edges: .top)
                        .mask(
                            LinearGradient(
                                stops: [
                                    .init(color: .black, location: 0.0),
                                    .init(color: .black.opacity(0.96), location: 0.72),
                                    .init(color: .clear, location: 1.0),
                                ],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                            .padding(.bottom, -14)
                            .ignoresSafeArea(edges: .top)
                        )
                        .allowsHitTesting(false)
                } else {
                    ChromePalette.sidebarSurface(dark: dark, increasedContrast: increased)
                }
            }
        }
    }

    private func highlighted(_ match: SearchTextMatch) -> AttributedString {
        AttributedString(SearchHighlightTheme.attributedSnippet(for: match))
    }
}

struct QuickOpenOverlay: View {
    @Environment(Workspace.self) private var workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var measuredContentHeight: CGFloat = 0

    var body: some View {
        if workspace.quickOpenVisible {
            let dark = colorScheme == .dark
            let increased = contrast == .increased
            let surfaceShape = RoundedRectangle(cornerRadius: ChromeMetrics.floatingSurfaceRadius, style: .continuous)
            let resultCount = workspace.quickOpenResults.count
            let listHeight = QuickOpenLayout.listHeight(
                resultCount: resultCount,
                measuredContentHeight: measuredContentHeight > 0 ? measuredContentHeight : nil
            )
            ZStack(alignment: .top) {
                Color.black.opacity(dark ? 0.24 : 0.11)
                    .ignoresSafeArea()
                    .onTapGesture { workspace.dismissQuickOpen() }
                quickOpenCard(
                    dark: dark,
                    increased: increased,
                    surfaceShape: surfaceShape,
                    resultCount: resultCount,
                    listHeight: listHeight
                )
                .padding(.top, 62)
                .frame(maxWidth: .infinity)
            }
            .zIndex(100)
            .onChange(of: resultCount) { _, _ in
                measuredContentHeight = 0
            }
        }
    }

    @ViewBuilder
    private func quickOpenCard(
        dark: Bool,
        increased: Bool,
        surfaceShape: RoundedRectangle,
        resultCount: Int,
        listHeight: CGFloat
    ) -> some View {
        let cardContent = VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(.secondary)
                SearchInput(
                    placeholder: "Search by title or path",
                    text: workspace.quickOpenQuery,
                    fontSize: 15,
                    focusOnAppear: true
                ) { query, marked in
                    workspace.updateQuickOpen(query: query, marked: marked)
                } onMove: { workspace.moveQuickOpenSelection($0) } onSubmit: {
                    workspace.activateQuickOpenSelection()
                } onDismiss: { workspace.dismissQuickOpen() }
                if !workspace.quickOpenQuery.isEmpty {
                    Button {
                        workspace.updateQuickOpen(query: "", marked: false)
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 14))
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .help(L10n.string("Clear search"))
                    .accessibilityLabel(L10n.string("Clear search"))
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 13)

            if resultCount > 0 {
                Rectangle()
                    .fill(ChromePalette.subtleDivider(increasedContrast: increased))
                    .frame(height: 1)
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: QuickOpenLayout.rowSpacing) {
                            ForEach(Array(workspace.quickOpenResults.indices), id: \.self) { index in
                                let result = workspace.quickOpenResults[index]
                                let isSelected = index == workspace.quickOpenSelection
                                Button {
                                    workspace.quickOpenSelection = index
                                    workspace.activateQuickOpenSelection()
                                } label: {
                                    ChromeInteractiveRow(selected: isSelected, cornerRadius: ChromeMetrics.rowRadius) { _ in
                                        HStack(spacing: 10) {
                                            Image(systemName: HortusFile.symbolName(forPath: result.path, isDirectory: false))
                                                .font(.system(size: 13.5))
                                                .foregroundStyle(isSelected ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                                                .frame(width: 18)
                                            VStack(alignment: .leading, spacing: 2) {
                                                Text(highlighted(result.title, ranges: result.titleMatches, isTitle: true))
                                                    .foregroundStyle(.primary)
                                                    .lineLimit(1)
                                                Text(highlighted(result.path, ranges: result.pathMatches, isTitle: false))
                                                    .foregroundStyle(increased ? .primary : .secondary)
                                                    .opacity(increased ? 0.92 : 0.88)
                                                    .lineLimit(1)
                                                    .truncationMode(.middle)
                                            }
                                            Spacer(minLength: 0)
                                        }
                                        .padding(.horizontal, 12)
                                        .frame(maxWidth: .infinity, minHeight: QuickOpenLayout.rowHeight, alignment: .leading)
                                    }
                                }
                                .buttonStyle(.plain)
                                .id(index)
                                .onHover { if $0 { workspace.quickOpenSelection = index } }
                            }
                        }
                        .padding(QuickOpenLayout.listVerticalPadding)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                            if resultCount <= 10, height > 0 {
                                measuredContentHeight = height
                            }
                        }
                    }
                    .frame(height: listHeight)
                    .onChange(of: workspace.quickOpenSelection) { _, index in
                        proxy.scrollTo(index)
                    }
                }
            } else if workspace.scanning {
                Rectangle()
                    .fill(ChromePalette.subtleDivider(increasedContrast: increased))
                    .frame(height: 1)
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(L10n.string("Loading notes")).font(.callout).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
            } else if !workspace.quickOpenQuery.isEmpty {
                Rectangle()
                    .fill(ChromePalette.subtleDivider(increasedContrast: increased))
                    .frame(height: 1)
                Text(L10n.string("No matching notes"))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 12)
            }
        }
        .frame(width: QuickOpenLayout.panelWidth)

        if increased {
            cardContent
                .background(.thickMaterial, in: surfaceShape)
                .overlay {
                    surfaceShape.strokeBorder(
                        ChromePalette.floatingSurfaceBorder(dark: dark, increasedContrast: true),
                        lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                    )
                }
                .shadow(color: .black.opacity(dark ? 0.42 : 0.18), radius: 24, y: 12)
                .shadow(color: .black.opacity(dark ? 0.24 : 0.08), radius: 4, y: 1)
        } else {
            cardContent
                .background(
                    Color(nsColor: .windowBackgroundColor).opacity(dark ? 0.56 : 0.62),
                    in: surfaceShape
                )
                .glassEffect(.regular, in: .rect(cornerRadius: ChromeMetrics.floatingSurfaceRadius, style: .continuous))
                .overlay {
                    surfaceShape.strokeBorder(
                        ChromePalette.floatingSurfaceBorder(dark: dark, increasedContrast: false),
                        lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: false)
                    )
                }
                .shadow(color: .black.opacity(dark ? 0.36 : 0.14), radius: 24, y: 12)
                .shadow(color: .black.opacity(dark ? 0.20 : 0.06), radius: 4, y: 1)
        }
    }

    private func highlighted(_ value: String, ranges: [SearchMatchRange], isTitle: Bool) -> AttributedString {
        let size = NSFont.preferredFont(forTextStyle: isTitle ? .callout : .caption1).pointSize
        return AttributedString(
            SearchHighlightTheme.attributedQuickOpenText(
                value,
                ranges: ranges,
                fontSize: size,
                baseWeight: isTitle ? .medium : .regular
            )
        )
    }
}
