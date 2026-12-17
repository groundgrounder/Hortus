import AppKit
import HortusApple
import HortusCore
import SwiftUI

// MARK: - 共享格式引擎元信息与空上下文

extension MarkdownFormatContext {
    nonisolated static let empty = MarkdownFormatContext(
        headingLevel: 0,
        bold: false,
        italic: false,
        strikethrough: false,
        highlight: false,
        inlineCode: false,
        inlineMath: false,
        link: false,
        wikilink: false,
        unorderedList: false,
        orderedList: false,
        taskList: false,
        blockquote: false,
        callout: false,
        codeBlock: false,
        mathBlock: false,
        table: false,
        diagram: false,
        frontmatter: false,
        formattingDisabled: false,
        blockFormattingDisabled: false
    )
}

extension MarkdownFormatAction {
    nonisolated static let headingActions: [MarkdownFormatAction] = [
        .paragraph, .heading1, .heading2, .heading3, .heading4, .heading5, .heading6,
    ]

    nonisolated static let inlineActions: [MarkdownFormatAction] = [
        .bold, .italic, .strikethrough, .highlight, .inlineCode, .inlineMath,
    ]

    nonisolated static let linkActions: [MarkdownFormatAction] = [
        .link, .wikilink,
    ]

    nonisolated static let listActions: [MarkdownFormatAction] = [
        .unorderedList, .orderedList, .taskList, .blockquote,
    ]

    nonisolated static let blockActions: [MarkdownFormatAction] = [
        .callout, .codeBlock, .blockMath, .table, .diagram, .horizontalRule,
    ]

    /// 全部 25 项规范顺序动作（与共享 Rust `MarkdownFormatAction` 一一对应）。
    nonisolated static let allActions: [MarkdownFormatAction] =
        headingActions + inlineActions + linkActions + listActions + blockActions

    /// 行内动作（表格单元格内允许执行的 8 项：6 行内 + 2 链接）。
    nonisolated var isInlineAction: Bool {
        switch self {
        case .bold, .italic, .strikethrough, .highlight, .inlineCode, .inlineMath, .link, .wikilink:
            true
        default:
            false
        }
    }

    nonisolated var accessibilitySuffix: String {
        switch self {
        case .paragraph: "paragraph"
        case .heading1: "heading-1"
        case .heading2: "heading-2"
        case .heading3: "heading-3"
        case .heading4: "heading-4"
        case .heading5: "heading-5"
        case .heading6: "heading-6"
        case .bold: "bold"
        case .italic: "italic"
        case .strikethrough: "strikethrough"
        case .highlight: "highlight"
        case .inlineCode: "inline-code"
        case .inlineMath: "inline-math"
        case .link: "link"
        case .wikilink: "wikilink"
        case .unorderedList: "unordered-list"
        case .orderedList: "ordered-list"
        case .taskList: "task-list"
        case .blockquote: "blockquote"
        case .callout: "callout"
        case .codeBlock: "code-block"
        case .blockMath: "block-math"
        case .table: "table"
        case .diagram: "diagram"
        case .horizontalRule: "horizontal-rule"
        }
    }

    nonisolated var accessibilityIdentifier: String {
        "format-toolbar-\(accessibilitySuffix)"
    }

    nonisolated var symbolName: String? {
        switch self {
        case .paragraph: "text.alignleft"
        case .heading1, .heading2, .heading3, .heading4, .heading5, .heading6: "textformat.size"
        case .bold: "bold"
        case .italic: "italic"
        case .strikethrough: "strikethrough"
        case .highlight: "highlighter"
        case .inlineCode: "chevron.left.forwardslash.chevron.right"
        case .inlineMath: "function"
        case .link: "link"
        case .wikilink: nil // 使用原生 Core Graphics 绘制的双括号模板图标 [[ ]]
        case .unorderedList: "list.bullet"
        case .orderedList: "list.number"
        case .taskList: "checklist"
        case .blockquote: "text.quote"
        case .callout: "info.circle"
        case .codeBlock: "curlybraces.square"
        case .blockMath: "sum"
        case .table: "tablecells"
        case .diagram: "point.3.connected.trianglepath.dotted"
        case .horizontalRule: "minus"
        }
    }

    @MainActor var localizedTitle: String {
        switch self {
        case .paragraph: L10n.string("Paragraph")
        case .heading1: L10n.string("Heading 1")
        case .heading2: L10n.string("Heading 2")
        case .heading3: L10n.string("Heading 3")
        case .heading4: L10n.string("Heading 4")
        case .heading5: L10n.string("Heading 5")
        case .heading6: L10n.string("Heading 6")
        case .bold: L10n.string("Bold")
        case .italic: L10n.string("Italic")
        case .strikethrough: L10n.string("Strikethrough")
        case .highlight: L10n.string("Highlight")
        case .inlineCode: L10n.string("Inline Code")
        case .inlineMath: L10n.string("Inline Math")
        case .link: L10n.string("Link")
        case .wikilink: L10n.string("Wikilink")
        case .unorderedList: L10n.string("Unordered List")
        case .orderedList: L10n.string("Ordered List")
        case .taskList: L10n.string("Task List")
        case .blockquote: L10n.string("Blockquote")
        case .callout: L10n.string("Callout")
        case .codeBlock: L10n.string("Code Block")
        case .blockMath: L10n.string("Math Block")
        case .table: L10n.string("Table")
        case .diagram: L10n.string("Diagram")
        case .horizontalRule: L10n.string("Horizontal Rule")
        }
    }

    @MainActor var localizedTooltip: String {
        switch self {
        case .bold: L10n.string("Bold ⌘B")
        case .italic: L10n.string("Italic ⌘I")
        default: localizedTitle
        }
    }

    @MainActor func iconImage(pointSize: CGFloat = 12.5, weight: NSFont.Weight = .medium) -> NSImage {
        if self == .wikilink {
            return FormatToolbarIcons.wikilinkIcon()
        }
        let config = NSImage.SymbolConfiguration(pointSize: pointSize, weight: weight)
        if let name = symbolName,
           let img = NSImage(systemSymbolName: name, accessibilityDescription: localizedTitle)?
            .withSymbolConfiguration(config)
        {
            img.isTemplate = true
            return img
        }
        let fallback = NSImage(systemSymbolName: "textformat", accessibilityDescription: localizedTitle)?
            .withSymbolConfiguration(config) ?? NSImage(size: NSSize(width: 13, height: 13))
        fallback.isTemplate = true
        return fallback
    }
}

private enum FormatToolbarIcons {
    /// 绘制 17×13 模板图标 `[[ ]]`，清晰区分双链与普通超链接。
    @MainActor static func wikilinkIcon() -> NSImage {
        let size = NSSize(width: 17, height: 13)
        let image = NSImage(size: size, flipped: true) { _ in
            NSColor.labelColor.setStroke()
            func bracket(x: CGFloat, open: Bool) {
                let p = NSBezierPath()
                let arm: CGFloat = open ? 1.9 : -1.9
                p.move(to: CGPoint(x: x + arm, y: 2.0))
                p.line(to: CGPoint(x: x, y: 2.0))
                p.line(to: CGPoint(x: x, y: 11.0))
                p.line(to: CGPoint(x: x + arm, y: 11.0))
                p.lineWidth = 1.25
                p.lineCapStyle = .round
                p.lineJoinStyle = .round
                p.stroke()
            }
            bracket(x: 1.5, open: true)
            bracket(x: 4.8, open: true)
            bracket(x: 12.2, open: false)
            bracket(x: 15.5, open: false)
            return true
        }
        image.isTemplate = true
        return image
    }
}

// MARK: - 显隐策略、几何令牌与响应式窄宽溢出纯函数

/// 文件夹窗口与单文件轻量窗共用的底部格式工具栏显隐真源。
enum FormatToolbarPolicy {
    nonisolated static func isVisible(
        hasDocument: Bool,
        isReading: Bool,
        isMarkdown: Bool,
        inFocusMode: Bool,
        isUserEnabled: Bool = true
    ) -> Bool {
        hasDocument && !isReading && isMarkdown && !inFocusMode && isUserEnabled
    }
}

/// 底部格式工具栏视觉与避让几何令牌：
/// `ShellView` 的底部拖拽手柄 `ResizeHandle(region: .bottom)` 高 8 pt、`.offset(y: -4)`，向上侵入正文底部 4 pt；
/// 工具栏总高 36 pt、按钮高 26 pt 垂直居中，确保底部留白 5 pt > 4 pt，按钮与手柄零命中冲突。
enum FormatToolbarMetrics {
    nonisolated static let barHeight: CGFloat = 36.0
    nonisolated static let buttonHeight: CGFloat = 26.0
    nonisolated static let bottomClearance: CGFloat = (barHeight - buttonHeight) / 2.0
    nonisolated static let bottomResizeHandleIntrusion: CGFloat = 4.0
    nonisolated static let buttonCornerRadius: CGFloat = ChromeMetrics.controlRadius
    nonisolated static let headingButtonWidth: CGFloat = 42.0
    nonisolated static let iconButtonWidth: CGFloat = 26.0
    nonisolated static let overflowButtonWidth: CGFloat = 26.0
    nonisolated static let itemSpacing: CGFloat = 2.0
    nonisolated static let groupDividerSlotWidth: CGFloat = 9.0
    nonisolated static let groupDividerHeight: CGFloat = 14.0
    nonisolated static let horizontalPadding: CGFloat = 10.0
}

enum FormatToolbarGroupKind: Int, CaseIterable, Equatable, Sendable {
    case heading = 0
    case inline = 1
    case links = 2
    case lists = 3
    case blocks = 4
}

enum FormatToolbarItem: Hashable, Sendable {
    case headingMenu
    case action(MarkdownFormatAction)

    nonisolated var group: FormatToolbarGroupKind {
        switch self {
        case .headingMenu:
            return .heading
        case let .action(action):
            switch action {
            case .paragraph, .heading1, .heading2, .heading3, .heading4, .heading5, .heading6:
                return .heading
            case .bold, .italic, .strikethrough, .highlight, .inlineCode, .inlineMath:
                return .inline
            case .link, .wikilink:
                return .links
            case .unorderedList, .orderedList, .taskList, .blockquote:
                return .lists
            case .callout, .codeBlock, .blockMath, .table, .diagram, .horizontalRule:
                return .blocks
            }
        }
    }

    nonisolated var coveredActions: [MarkdownFormatAction] {
        switch self {
        case .headingMenu:
            MarkdownFormatAction.headingActions
        case let .action(action):
            [action]
        }
    }

    nonisolated var width: CGFloat {
        switch self {
        case .headingMenu: FormatToolbarMetrics.headingButtonWidth
        case .action: FormatToolbarMetrics.iconButtonWidth
        }
    }

    nonisolated var accessibilityIdentifier: String {
        switch self {
        case .headingMenu: "format-toolbar-heading"
        case let .action(action): action.accessibilityIdentifier
        }
    }
}

struct FormatToolbarPartition: Equatable, Sendable {
    let visibleGroups: [[FormatToolbarItem]]
    let overflowItems: [FormatToolbarItem]
    let totalWidth: CGFloat

    nonisolated var visibleItems: [FormatToolbarItem] {
        visibleGroups.flatMap { $0 }
    }

    nonisolated var showsOverflowButton: Bool {
        !overflowItems.isEmpty
    }

    nonisolated var visibleActions: [MarkdownFormatAction] {
        visibleItems.flatMap(\.coveredActions)
    }

    nonisolated var overflowActions: [MarkdownFormatAction] {
        overflowItems.flatMap(\.coveredActions)
    }

    nonisolated var allCoveredActions: [MarkdownFormatAction] {
        visibleActions + overflowActions
    }
}

enum FormatToolbarLayout {
    /// 5 组顶层项（共 19 个控件，完整映射 25 项 MarkdownFormatAction）。
    nonisolated static let canonicalGroups: [[FormatToolbarItem]] = [
        [.headingMenu],
        MarkdownFormatAction.inlineActions.map(FormatToolbarItem.action),
        MarkdownFormatAction.linkActions.map(FormatToolbarItem.action),
        MarkdownFormatAction.listActions.map(FormatToolbarItem.action),
        MarkdownFormatAction.blockActions.map(FormatToolbarItem.action),
    ]

    nonisolated static let canonicalItems: [FormatToolbarItem] = canonicalGroups.flatMap { $0 }

    nonisolated static func contentWidth(
        groups: [[FormatToolbarItem]],
        hasOverflow: Bool
    ) -> CGFloat {
        var width: CGFloat = 0
        for (index, group) in groups.enumerated() {
            if index > 0 {
                width += FormatToolbarMetrics.groupDividerSlotWidth
            }
            for (itemIndex, item) in group.enumerated() {
                if itemIndex > 0 {
                    width += FormatToolbarMetrics.itemSpacing
                }
                width += item.width
            }
        }
        if hasOverflow {
            if !groups.isEmpty {
                width += FormatToolbarMetrics.groupDividerSlotWidth
            }
            width += FormatToolbarMetrics.overflowButtonWidth
        }
        return width
    }

    nonisolated static func totalWidth(
        groups: [[FormatToolbarItem]],
        hasOverflow: Bool,
        horizontalPadding: CGFloat = FormatToolbarMetrics.horizontalPadding
    ) -> CGFloat {
        contentWidth(groups: groups, hasOverflow: hasOverflow) + horizontalPadding * 2
    }

    /// 窄宽按尾部优先级收折：优先整组折叠避免孤立碎片；极窄宽度再从末组尾部逐项收折，
    /// 保证任何宽度下总宽 <= availableWidth 且可见项与溢出项并集完整覆盖全部 25 项动作。
    nonisolated static func compute(availableWidth: CGFloat) -> FormatToolbarPartition {
        let usableWidth = max(0, availableWidth)
        let pad = FormatToolbarMetrics.horizontalPadding
        let full = totalWidth(groups: canonicalGroups, hasOverflow: false, horizontalPadding: pad)
        if full <= usableWidth {
            return FormatToolbarPartition(
                visibleGroups: canonicalGroups,
                overflowItems: [],
                totalWidth: full
            )
        }

        // 先尝试按完整分组从尾部向头部收折（保留组语义完整，480/380/280 pt 档位清晰齐整）。
        for keepCount in stride(from: canonicalGroups.count - 1, through: 1, by: -1) {
            let kept = Array(canonicalGroups.prefix(keepCount))
            let required = totalWidth(groups: kept, hasOverflow: true, horizontalPadding: pad)
            if required <= usableWidth {
                let overflow = canonicalGroups.dropFirst(keepCount).flatMap { $0 }
                return FormatToolbarPartition(
                    visibleGroups: kept,
                    overflowItems: overflow,
                    totalWidth: required
                )
            }
        }

        // 极窄宽度回退：从尾部逐项折叠，直至完全贴合可用宽度。
        var keptGroups = Array(canonicalGroups.prefix(2))
        var droppedFromKept: [FormatToolbarItem] = []
        let tailOverflow = canonicalGroups.dropFirst(2).flatMap { $0 }
        while !keptGroups.isEmpty {
            let required = totalWidth(groups: keptGroups, hasOverflow: true, horizontalPadding: pad)
            if required <= usableWidth {
                return FormatToolbarPartition(
                    visibleGroups: keptGroups,
                    overflowItems: droppedFromKept.reversed() + tailOverflow,
                    totalWidth: required
                )
            }
            let lastIndex = keptGroups.count - 1
            if let removed = keptGroups[lastIndex].popLast() {
                droppedFromKept.append(removed)
            }
            if keptGroups[lastIndex].isEmpty {
                keptGroups.removeLast()
            }
        }

        let effectivePad = min(pad, max(0, (usableWidth - FormatToolbarMetrics.overflowButtonWidth) / 2))
        let overflowOnlyWidth = totalWidth(groups: [], hasOverflow: true, horizontalPadding: effectivePad)
        return FormatToolbarPartition(
            visibleGroups: [],
            overflowItems: canonicalItems,
            totalWidth: min(usableWidth, overflowOnlyWidth)
        )
    }
}

// MARK: - 文档级可观测工具栏状态

/// 每篇 `NoteDocument` 独立持有的格式工具栏可观测状态，避免跨标签串态与无效重绘。
@Observable @MainActor
final class FormatToolbarState {
    private(set) var context: MarkdownFormatContext = .empty
    private(set) var isComposing = false
    private(set) var isEditingTableCell = false
    private(set) var isReadOnlyOrLocked = false

    func update(
        context: MarkdownFormatContext? = nil,
        isComposing: Bool? = nil,
        isEditingTableCell: Bool? = nil,
        isReadOnlyOrLocked: Bool? = nil
    ) {
        if let context, self.context != context {
            self.context = context
        }
        if let isComposing, self.isComposing != isComposing {
            self.isComposing = isComposing
        }
        if let isEditingTableCell, self.isEditingTableCell != isEditingTableCell {
            self.isEditingTableCell = isEditingTableCell
        }
        if let isReadOnlyOrLocked, self.isReadOnlyOrLocked != isReadOnlyOrLocked {
            self.isReadOnlyOrLocked = isReadOnlyOrLocked
        }
    }

    func reset() {
        update(
            context: .empty,
            isComposing: false,
            isEditingTableCell: false,
            isReadOnlyOrLocked: false
        )
    }

    var isFullyDisabled: Bool {
        isReadOnlyOrLocked || isComposing || context.formattingDisabled
            || context.frontmatter || context.codeBlock || context.mathBlock
    }

    var isBlockFormattingDisabled: Bool {
        isFullyDisabled || context.blockFormattingDisabled || isEditingTableCell
    }

    func isEnabled(_ action: MarkdownFormatAction, externalLocked: Bool = false) -> Bool {
        if externalLocked || isFullyDisabled {
            return false
        }
        if isBlockFormattingDisabled {
            return action.isInlineAction
        }
        return true
    }

    func isActive(_ action: MarkdownFormatAction) -> Bool {
        switch action {
        case .paragraph:
            context.headingLevel == 0
                && !context.formattingDisabled
                && !context.blockFormattingDisabled
                && !isEditingTableCell
        case .heading1: context.headingLevel == 1
        case .heading2: context.headingLevel == 2
        case .heading3: context.headingLevel == 3
        case .heading4: context.headingLevel == 4
        case .heading5: context.headingLevel == 5
        case .heading6: context.headingLevel == 6
        case .bold: context.bold
        case .italic: context.italic
        case .strikethrough: context.strikethrough
        case .highlight: context.highlight
        case .inlineCode: context.inlineCode
        case .inlineMath: context.inlineMath
        case .link: context.link
        case .wikilink: context.wikilink
        case .unorderedList: context.unorderedList
        case .orderedList: context.orderedList
        case .taskList: context.taskList
        case .blockquote: context.blockquote
        case .callout: context.callout
        case .codeBlock: context.codeBlock && !context.diagram
        case .blockMath: context.mathBlock
        case .table: context.table || isEditingTableCell
        case .diagram: context.diagram
        case .horizontalRule: false
        }
    }

    var isHeadingTriggerActive: Bool {
        context.headingLevel >= 1 && context.headingLevel <= 6
    }

    var headingTriggerLabel: String {
        if context.headingLevel >= 1 && context.headingLevel <= 6 {
            return "H\(context.headingLevel)"
        }
        return "T"
    }
}

// MARK: - 原生底部格式工具栏视图（零焦点抢夺 AppKit 控件层 + SwiftUI 外壳）

struct FormatToolbarView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let state: FormatToolbarState
    var isExternalLocked: Bool = false
    let onAction: (MarkdownFormatAction) -> Void

    @State private var availableWidth: CGFloat = 800

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let hairline = ChromeMetrics.hairlineBorderWidth(increasedContrast: increased)
        FormatToolbarStripRepresentable(
            context: state.context,
            isComposing: state.isComposing,
            isEditingTableCell: state.isEditingTableCell,
            isReadOnlyOrLocked: state.isReadOnlyOrLocked || isExternalLocked,
            dark: dark,
            increasedContrast: increased,
            availableWidth: availableWidth,
            onAction: onAction
        )
        .frame(maxWidth: .infinity)
        .frame(height: FormatToolbarMetrics.barHeight)
        .background(Self.barSurface(dark: dark, increasedContrast: increased))
        .overlay(alignment: .top) {
            Rectangle()
                .fill(ChromePalette.chromeHairline(dark: dark, increasedContrast: increased))
                .frame(height: hairline)
                .allowsHitTesting(false)
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width in
            if width > 1, abs(availableWidth - width) > 0.5 {
                availableWidth = width
            }
        }
    }

    /// 与编辑正文和底部终端面板协调的克制浅/深底色（拒绝厚重边框或花哨彩带）。
    private static func barSurface(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return increasedContrast
                ? Color(red: 0.141, green: 0.149, blue: 0.169)
                : Color(red: 0.125, green: 0.133, blue: 0.149)
        }
        return increasedContrast
            ? Color(red: 0.961, green: 0.965, blue: 0.976)
            : Color(red: 0.980, green: 0.982, blue: 0.988)
    }
}

private struct FormatToolbarStripRepresentable: NSViewRepresentable {
    let context: MarkdownFormatContext
    let isComposing: Bool
    let isEditingTableCell: Bool
    let isReadOnlyOrLocked: Bool
    let dark: Bool
    let increasedContrast: Bool
    let availableWidth: CGFloat
    let onAction: (MarkdownFormatAction) -> Void

    func makeNSView(context: Context) -> FormatToolbarStripView {
        let strip = FormatToolbarStripView(frame: .zero)
        strip.onAction = onAction
        apply(to: strip)
        return strip
    }

    func updateNSView(_ strip: FormatToolbarStripView, context: Context) {
        strip.onAction = onAction
        apply(to: strip)
    }

    private func apply(to strip: FormatToolbarStripView) {
        strip.apply(
            context: context,
            isComposing: isComposing,
            isEditingTableCell: isEditingTableCell,
            isReadOnlyOrLocked: isReadOnlyOrLocked,
            dark: dark,
            increasedContrast: increasedContrast,
            availableWidth: availableWidth
        )
    }
}

/// 纯 AppKit 底部格式按钮条：全部子按钮 `refusesFirstResponder = true` 且容器拒收焦点，
/// 保障点击任意按钮、弹出标题/溢出菜单或空白区均不触发 `DiagramTextView` 或 `TableCellEditorTextView` 失焦。
@MainActor
final class FormatToolbarStripView: NSView {
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { false }
    override var canBecomeKeyView: Bool { false }
    override func becomeFirstResponder() -> Bool { false }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func mouseDown(with event: NSEvent) {
        // 吞掉背景空白点击，避免交由上层响应链误触发编辑器失焦。
    }

    var onAction: ((MarkdownFormatAction) -> Void)?

    private final class MenuActionBox: NSObject {
        let action: MarkdownFormatAction
        init(_ action: MarkdownFormatAction) { self.action = action }
    }

    /// 零焦点抢夺原生按钮：复用 `ChromeAesthetics` 圆角、悬停、强调激活与增强对比度描边令牌。
    @MainActor
    final class ItemButton: NSButton {
        enum Kind {
            case heading
            case action(MarkdownFormatAction)
            case overflow
        }

        let kind: Kind
        var isActiveState = false {
            didSet { if oldValue != isActiveState { needsDisplay = true } }
        }
        var headingLabelText = "T" {
            didSet { if oldValue != headingLabelText { needsDisplay = true } }
        }
        var darkAppearance = false {
            didSet { if oldValue != darkAppearance { needsDisplay = true } }
        }
        var increasedContrast = false {
            didSet { if oldValue != increasedContrast { needsDisplay = true } }
        }
        var templateIcon: NSImage? {
            didSet { needsDisplay = true }
        }

        private var hovering = false
        private var tracking: NSTrackingArea?

        override var acceptsFirstResponder: Bool { false }
        override var canBecomeKeyView: Bool { false }
        override func becomeFirstResponder() -> Bool { false }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func isAccessibilitySelected() -> Bool { isActiveState }

        init(kind: Kind, target: AnyObject?, selector: Selector) {
            self.kind = kind
            super.init(frame: .zero)
            self.target = target
            self.action = selector
            title = ""
            isBordered = false
            bezelStyle = .inline
            setButtonType(.momentaryPushIn)
            refusesFirstResponder = true
            focusRingType = .none
            wantsLayer = true
            layer?.cornerRadius = FormatToolbarMetrics.buttonCornerRadius
            layer?.cornerCurve = .continuous
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let tracking { removeTrackingArea(tracking) }
            let area = NSTrackingArea(
                rect: bounds,
                options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                owner: self
            )
            addTrackingArea(area)
            tracking = area
        }

        override func mouseEntered(with event: NSEvent) {
            hovering = true
            needsDisplay = true
        }

        override func mouseExited(with event: NSEvent) {
            hovering = false
            needsDisplay = true
        }

        override func draw(_ dirtyRect: NSRect) {
            let radius = FormatToolbarMetrics.buttonCornerRadius
            let bgPath = NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius)

            if isEnabled && isActiveState {
                NSColor.controlAccentColor.withAlphaComponent(increasedContrast ? 0.24 : 0.14).setFill()
                bgPath.fill()
                if increasedContrast {
                    let strokePath = NSBezierPath(
                        roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5),
                        xRadius: max(0, radius - 0.5),
                        yRadius: max(0, radius - 0.5)
                    )
                    strokePath.lineWidth = ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                    NSColor.controlAccentColor.withAlphaComponent(0.72).setStroke()
                    strokePath.stroke()
                }
            } else if isEnabled && hovering {
                NSColor.labelColor.withAlphaComponent(increasedContrast ? 0.14 : 0.06).setFill()
                bgPath.fill()
            }

            let tint: NSColor
            if !isEnabled {
                tint = NSColor.tertiaryLabelColor
            } else if isActiveState {
                tint = NSColor.controlAccentColor
            } else if hovering {
                tint = NSColor.labelColor
            } else {
                tint = NSColor.labelColor.withAlphaComponent(darkAppearance ? 0.86 : 0.82)
            }

            switch kind {
            case .heading:
                drawHeadingContent(tint: tint)
            case .action, .overflow:
                if let icon = templateIcon {
                    drawTintedImage(icon, tint: tint, in: bounds)
                }
            }
        }

        private func drawHeadingContent(tint: NSColor) {
            let isHeadingLevel = headingLabelText != "T"
            let font = NSFont.systemFont(ofSize: isHeadingLevel ? 11.5 : 12.5, weight: .semibold)
            let attrs: [NSAttributedString.Key: Any] = [
                .font: font,
                .foregroundColor: tint,
            ]
            let label = headingLabelText as NSString
            let textSize = label.size(withAttributes: attrs)
            let chevronConfig = NSImage.SymbolConfiguration(pointSize: 8.0, weight: .semibold)
            let chevron = NSImage(systemSymbolName: "chevron.down", accessibilityDescription: nil)?
                .withSymbolConfiguration(chevronConfig)
            chevron?.isTemplate = true
            let chevronSize = chevron?.size ?? CGSize(width: 8, height: 5)
            let gap: CGFloat = 3.0
            let totalWidth = textSize.width + gap + chevronSize.width
            let startX = floor((bounds.width - totalWidth) / 2.0)
            let textY = floor((bounds.height - textSize.height) / 2.0)
            label.draw(at: NSPoint(x: startX, y: textY), withAttributes: attrs)
            if let chevron {
                let chevronRect = NSRect(
                    x: startX + textSize.width + gap,
                    y: floor((bounds.height - chevronSize.height) / 2.0) + 0.5,
                    width: chevronSize.width,
                    height: chevronSize.height
                )
                drawTintedImage(chevron, tint: tint.withAlphaComponent(isEnabled ? 0.80 : 0.60), in: chevronRect)
            }
        }

        private func drawTintedImage(_ image: NSImage, tint: NSColor, in container: NSRect) {
            let imgSize = image.size
            guard imgSize.width > 0, imgSize.height > 0 else { return }
            let drawRect = NSRect(
                x: floor(container.midX - imgSize.width / 2.0),
                y: floor(container.midY - imgSize.height / 2.0),
                width: imgSize.width,
                height: imgSize.height
            )
            // 先在当前有效外观下解析精确 RGBA，再用 .sourceIn 让禁用态半透明前景色完整替代模板 Alpha。
            let resolvedTint = tint.usingColorSpace(.extendedSRGB) ?? tint
            let tinted = NSImage(size: imgSize, flipped: false) { rect in
                image.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1.0, respectFlipped: true, hints: nil)
                resolvedTint.set()
                rect.fill(using: .sourceIn)
                return true
            }
            tinted.draw(in: drawRect, from: .zero, operation: .sourceOver, fraction: 1.0, respectFlipped: true, hints: nil)
        }
    }

    private let mirrorState = FormatToolbarState()
    private var darkAppearance = false
    private var increasedContrast = false
    private var lastLayoutWidth: CGFloat = 0
    private(set) var currentPartition = FormatToolbarLayout.compute(availableWidth: 800)

    private var itemButtons: [FormatToolbarItem: ItemButton] = [:]
    private var overflowButton: ItemButton!
    private var dividers: [NSView] = []

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityElement(false)
        setAccessibilityRole(.toolbar)
        setAccessibilityLabel(L10n.string("Formatting Toolbar"))
        setAccessibilityIdentifier("format-toolbar")
        buildControls()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private func buildControls() {
        for item in FormatToolbarLayout.canonicalItems {
            let button: ItemButton
            switch item {
            case .headingMenu:
                button = ItemButton(kind: .heading, target: self, selector: #selector(handleHeadingClick(_:)))
                let headingTitle = L10n.string("Heading")
                button.toolTip = headingTitle
                button.setAccessibilityLabel(headingTitle)
                button.setAccessibilityIdentifier(item.accessibilityIdentifier)
            case let .action(action):
                button = ItemButton(kind: .action(action), target: self, selector: #selector(handleActionClick(_:)))
                button.templateIcon = action.iconImage()
                button.toolTip = action.localizedTooltip
                button.setAccessibilityLabel(action.localizedTitle)
                button.setAccessibilityIdentifier(item.accessibilityIdentifier)
            }
            button.isHidden = true
            addSubview(button)
            itemButtons[item] = button
        }

        let moreButton = ItemButton(kind: .overflow, target: self, selector: #selector(handleOverflowClick(_:)))
        let moreConfig = NSImage.SymbolConfiguration(pointSize: 13.0, weight: .medium)
        let moreIcon = NSImage(systemSymbolName: "ellipsis", accessibilityDescription: L10n.string("More Formats"))?
            .withSymbolConfiguration(moreConfig)
        moreIcon?.isTemplate = true
        moreButton.templateIcon = moreIcon
        let moreTitle = L10n.string("More Formats")
        moreButton.toolTip = moreTitle
        moreButton.setAccessibilityLabel(moreTitle)
        moreButton.setAccessibilityIdentifier("format-toolbar-more")
        moreButton.isHidden = true
        addSubview(moreButton)
        overflowButton = moreButton

        for _ in 0..<5 {
            let divider = NSView(frame: .zero)
            divider.wantsLayer = true
            divider.isHidden = true
            addSubview(divider)
            dividers.append(divider)
        }
    }

    func apply(
        context: MarkdownFormatContext,
        isComposing: Bool,
        isEditingTableCell: Bool,
        isReadOnlyOrLocked: Bool,
        dark: Bool,
        increasedContrast: Bool,
        availableWidth: CGFloat
    ) {
        mirrorState.update(
            context: context,
            isComposing: isComposing,
            isEditingTableCell: isEditingTableCell,
            isReadOnlyOrLocked: isReadOnlyOrLocked
        )
        darkAppearance = dark
        self.increasedContrast = increasedContrast
        let effectiveWidth = bounds.width > 1 ? bounds.width : availableWidth
        currentPartition = FormatToolbarLayout.compute(availableWidth: effectiveWidth)
        lastLayoutWidth = effectiveWidth
        updateControlStates()
        layoutControls(inWidth: effectiveWidth)
    }

    override func layout() {
        super.layout()
        guard bounds.width > 1 else { return }
        if abs(bounds.width - lastLayoutWidth) > 0.5 {
            lastLayoutWidth = bounds.width
            currentPartition = FormatToolbarLayout.compute(availableWidth: bounds.width)
            updateControlStates()
        }
        layoutControls(inWidth: bounds.width)
    }

    private func updateControlStates() {
        let dividerColor = ChromePalette.nsChromeHairline(dark: darkAppearance, increasedContrast: increasedContrast)
            .withAlphaComponent(increasedContrast ? 0.45 : 0.22)
        for divider in dividers {
            divider.layer?.backgroundColor = dividerColor.cgColor
        }

        for (item, button) in itemButtons {
            button.darkAppearance = darkAppearance
            button.increasedContrast = increasedContrast
            switch item {
            case .headingMenu:
                button.isEnabled = mirrorState.isEnabled(.heading1)
                button.isActiveState = mirrorState.isHeadingTriggerActive
                button.headingLabelText = mirrorState.headingTriggerLabel
                button.setAccessibilityValue(mirrorState.headingTriggerLabel)
            case let .action(action):
                button.isEnabled = mirrorState.isEnabled(action)
                button.isActiveState = mirrorState.isActive(action)
                button.setAccessibilityValue(button.isActiveState ? 1 : 0)
            }
        }

        let overflowActions = currentPartition.overflowActions
        let anyOverflowEnabled = overflowActions.contains { mirrorState.isEnabled($0) }
        let anyOverflowActive = overflowActions.contains { mirrorState.isEnabled($0) && mirrorState.isActive($0) }
        overflowButton.darkAppearance = darkAppearance
        overflowButton.increasedContrast = increasedContrast
        overflowButton.isEnabled = anyOverflowEnabled
        overflowButton.isActiveState = anyOverflowActive
    }

    private func layoutControls(inWidth width: CGFloat) {
        let barWidth = max(0, width)
        let contentW = FormatToolbarLayout.contentWidth(
            groups: currentPartition.visibleGroups,
            hasOverflow: currentPartition.showsOverflowButton
        )
        let startX = max(0, floor((barWidth - contentW) / 2.0))
        let buttonY = FormatToolbarMetrics.bottomClearance
        let buttonH = FormatToolbarMetrics.buttonHeight
        let dividerH = FormatToolbarMetrics.groupDividerHeight
        let dividerY = floor((FormatToolbarMetrics.barHeight - dividerH) / 2.0)
        let dividerLineW = ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast)

        let visibleSet = Set(currentPartition.visibleItems)
        for (item, button) in itemButtons where !visibleSet.contains(item) {
            button.isHidden = true
        }
        for divider in dividers {
            divider.isHidden = true
        }

        var x = startX
        var dividerIndex = 0
        for (groupIdx, group) in currentPartition.visibleGroups.enumerated() {
            if groupIdx > 0, dividerIndex < dividers.count {
                let slot = FormatToolbarMetrics.groupDividerSlotWidth
                let div = dividers[dividerIndex]
                div.frame = NSRect(
                    x: floor(x + (slot - dividerLineW) / 2.0),
                    y: dividerY,
                    width: dividerLineW,
                    height: dividerH
                )
                div.isHidden = false
                dividerIndex += 1
                x += slot
            }
            for (itemIdx, item) in group.enumerated() {
                if itemIdx > 0 {
                    x += FormatToolbarMetrics.itemSpacing
                }
                if let button = itemButtons[item] {
                    button.frame = NSRect(x: x, y: buttonY, width: item.width, height: buttonH)
                    button.isHidden = false
                }
                x += item.width
            }
        }

        if currentPartition.showsOverflowButton {
            if !currentPartition.visibleGroups.isEmpty, dividerIndex < dividers.count {
                let slot = FormatToolbarMetrics.groupDividerSlotWidth
                let div = dividers[dividerIndex]
                div.frame = NSRect(
                    x: floor(x + (slot - dividerLineW) / 2.0),
                    y: dividerY,
                    width: dividerLineW,
                    height: dividerH
                )
                div.isHidden = false
                x += slot
            }
            overflowButton.frame = NSRect(
                x: x,
                y: buttonY,
                width: FormatToolbarMetrics.overflowButtonWidth,
                height: buttonH
            )
            overflowButton.isHidden = false
        } else {
            overflowButton.isHidden = true
        }
    }

    // MARK: - 菜单构建与点击分发

    func buildHeadingMenu() -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        let paragraphItem = makeMenuItem(for: .paragraph, includeIcon: false)
        menu.addItem(paragraphItem)
        menu.addItem(.separator())
        for action in MarkdownFormatAction.headingActions.dropFirst() {
            menu.addItem(makeMenuItem(for: action, includeIcon: false))
        }
        return menu
    }

    func buildOverflowMenu() -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        var lastGroup: FormatToolbarGroupKind?
        for item in currentPartition.overflowItems {
            if let previous = lastGroup, previous != item.group {
                menu.addItem(.separator())
            }
            lastGroup = item.group
            switch item {
            case .headingMenu:
                let submenuItem = NSMenuItem(title: L10n.string("Heading"), action: nil, keyEquivalent: "")
                submenuItem.isEnabled = mirrorState.isEnabled(.heading1)
                submenuItem.submenu = buildHeadingMenu()
                menu.addItem(submenuItem)
            case let .action(action):
                menu.addItem(makeMenuItem(for: action, includeIcon: true))
            }
        }
        return menu
    }

    private func makeMenuItem(for action: MarkdownFormatAction, includeIcon: Bool) -> NSMenuItem {
        let item = NSMenuItem(
            title: action.localizedTitle,
            action: #selector(handleMenuAction(_:)),
            keyEquivalent: ""
        )
        item.target = self
        item.representedObject = MenuActionBox(action)
        item.isEnabled = mirrorState.isEnabled(action)
        item.state = mirrorState.isActive(action) ? .on : .off
        if includeIcon {
            item.image = action.iconImage(pointSize: 12.0, weight: .regular)
        }
        return item
    }

    @objc private func handleActionClick(_ sender: NSButton) {
        guard let button = sender as? ItemButton, button.isEnabled,
              case let .action(action) = button.kind else { return }
        onAction?(action)
    }

    @objc private func handleHeadingClick(_ sender: NSButton) {
        guard sender.isEnabled else { return }
        let menu = buildHeadingMenu()
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: sender.bounds.maxY + 4), in: sender)
    }

    @objc private func handleOverflowClick(_ sender: NSButton) {
        guard sender.isEnabled, currentPartition.showsOverflowButton else { return }
        let menu = buildOverflowMenu()
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: sender.bounds.maxY + 4), in: sender)
    }

    @objc private func handleMenuAction(_ sender: NSMenuItem) {
        guard sender.isEnabled, let box = sender.representedObject as? MenuActionBox else { return }
        onAction?(box.action)
    }

    // MARK: - 测试观测辅助

    func button(for item: FormatToolbarItem) -> NSButton? {
        itemButtons[item]
    }

    var overflowButtonView: NSButton {
        overflowButton
    }
}
