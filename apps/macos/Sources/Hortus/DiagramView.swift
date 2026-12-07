import AppKit
import HortusCore

@MainActor
final class DiagramView: NSView {
    private(set) var prepared: PreparedScene
    var onToggle: ((String) -> Void)?
    var onSourceRange: ((NSRange) -> Void)?
    var onEditSource: (() -> Void)?
    var onReadingDoubleClick: (() -> Void)?
    var onFocus: (() -> Void)?
    var onOpenLink: ((String, String?) -> Void)?
    var exportRequestProvider: (() -> DiagramExportRequest?)?
    /// 最近一次触发 `onSourceRange` 的命中区域（视图自身坐标），供阅读态测算实测 `viewportOffset`。
    private(set) var lastInteractionRectInSelf: CGRect?
    var highlightedNodeID: String? {
        didSet { if oldValue != highlightedNodeID { needsDisplay = true } }
    }
    /// 仅在显式实拍/自检参数下保持悬浮专注胶囊可见，正常运行时严格按悬停显隐。
    static var alwaysShowFocusButtonForInspection = false
    private var hover: NSTrackingArea?
    private lazy var focusButton: DiagramFocusCapsuleButton = {
        let button = DiagramFocusCapsuleButton(title: L10n.string("Focus"), target: self, action: #selector(enterFocus))
        button.isHidden = !(Self.alwaysShowFocusButtonForInspection && onFocus != nil)
        addSubview(button)
        return button
    }()
    /// 只读暴露悬浮专注胶囊按钮，供测试校验几何安全内边距、悬停态与无障碍标识。
    var inspectionFocusButton: DiagramFocusCapsuleButton { focusButton }
    private var nodes: [DiagramAccessibilityNode] = []
    private var edges: [DiagramAccessibilityEdge] = []
    override var isFlipped: Bool { true }

    init(prepared: PreparedScene) {
        self.prepared = prepared
        super.init(frame: NSRect(x: 0, y: 0, width: prepared.scene.width, height: prepared.scene.height))
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel(L10n.string("Mermaid diagram"))
        update(prepared)
    }
    func update(_ prepared: PreparedScene) {
        self.prepared = prepared
        let hits = prepared.scene.hitRegions
        let sameContent = nodes.count == hits.count && zip(nodes, hits).allSatisfy { node, hit in
            node.hit.nodeId == hit.nodeId && node.hit.label == hit.label && node.hit.prefix == hit.prefix
                && node.hit.canCollapse == hit.canCollapse && node.hit.collapsed == hit.collapsed
                && node.hit.linkTarget == hit.linkTarget && node.hit.linkHeading == hit.linkHeading
        }
        if sameContent { for (node, hit) in zip(nodes, hits) { node.hit = hit } }
        else {
            // 折叠后保留仍可见节点的对象，让辅助技术继续持有当前焦点。
            // 场景可能为镜像胶囊复用 nodeId；这里必须去重，不能让运行时陷阱终结应用。
            let previous = Dictionary(nodes.map { ($0.hit.nodeId, $0) },
                                      uniquingKeysWith: { first, _ in first })
            nodes = hits.map { hit in
                let node = previous[hit.nodeId] ?? DiagramAccessibilityNode(hit: hit, owner: self)
                node.update(hit)
                return node
            }
            if !previous.isEmpty { NSAccessibility.post(element: self, notification: .layoutChanged) }
        }
        let previousEdges = Dictionary(edges.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let labelBounds: [UInt64: CGRect] = Dictionary(prepared.scene.primitives.compactMap { primitive -> (UInt64, CGRect)? in
            guard case let .labelBackground(id, rect, _) = primitive else { return nil }
            return (id, rect.cgRect)
        }, uniquingKeysWith: { first, _ in first })
        edges = prepared.scene.primitives.compactMap { primitive -> DiagramAccessibilityEdge? in
            guard case let .graphPath(id, _, points, _, _, _, _, _, _, _, _, _) = primitive,
                  let first = points.first else { return nil }
            let pathBounds = points.dropFirst().reduce(CGRect(origin: first.cgPoint, size: .zero)) {
                $0.union(CGRect(origin: $1.cgPoint, size: .zero))
            }.insetBy(dx: -5, dy: -5)
            let edge = previousEdges[id] ?? DiagramAccessibilityEdge(id: id, owner: self)
            edge.update(label: prepared.edgeLabels[id] ?? "", bounds: labelBounds[id] ?? pathBounds)
            return edge
        }
        needsDisplay = true
        layoutFocusButton()
        window?.invalidateCursorRects(for: self)
    }
    override func accessibilityChildren() -> [Any]? { nodes + edges.map { $0 as NSAccessibilityElement } }
    var accessibilityNodeCount: Int { nodes.count }
    var accessibilityEdgeCount: Int { edges.count }
    func screenPoint(_ point: CGPoint) -> ScenePoint {
        let value = window?.convertPoint(toScreen: convert(point, to: nil)) ?? point
        return ScenePoint(x: value.x, y: value.y)
    }
    func viewportAnchors() -> [DiagramViewportAnchor] {
        prepared.scene.hitRegions.filter { $0.rect.cgRect.intersects(visibleRect) }.map {
            DiagramViewportAnchor(nodeId: $0.nodeId, screenCenter: screenPoint(CGPoint(x: $0.rect.cgRect.midX, y: $0.rect.cgRect.midY)))
        }
    }
    func detach() {
        nodes = []
        edges = []
        onToggle = nil
        onEditSource = nil
        onReadingDoubleClick = nil
        onSourceRange = nil
        onFocus = nil
        onOpenLink = nil
        exportRequestProvider = nil
        lastInteractionRectInSelf = nil
        highlightedNodeID = nil
        removeFromSuperview()
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    override func layout() {
        super.layout()
        layoutFocusButton()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let hover { removeTrackingArea(hover) }
        let area = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(area); hover = area
        layoutFocusButton()
    }

    private func layoutFocusButton() {
        let size = focusButton.preferredSize(forAvailableWidth: bounds.width)
        let trailing = DiagramFocusCapsuleButton.trailingInset
        let top = DiagramFocusCapsuleButton.topInset
        let x = max(6, bounds.width - size.width - trailing)
        let y = max(4, min(top, bounds.height - size.height - 4))
        let width = min(size.width, max(0, bounds.width - x - 4))
        let height = min(size.height, max(0, bounds.height - y - 4))
        focusButton.frame = NSRect(x: x, y: y, width: width, height: height)
        if Self.alwaysShowFocusButtonForInspection {
            focusButton.isHidden = onFocus == nil
        }
    }

    /// 编辑态且笔记可写时允许双击空白区展开图块源码。
    var canEditSource: Bool {
        guard onEditSource != nil, let host = superview as? DiagramTextView else { return false }
        return !host.isReading && host.isEditable
    }
    override func mouseEntered(with event: NSEvent) {
        layoutFocusButton()
        focusButton.isHidden = onFocus == nil
    }
    override func mouseExited(with event: NSEvent) {
        if !Self.alwaysShowFocusButtonForInspection {
            focusButton.isHidden = true
        }
    }
    @objc private func enterFocus() { onFocus?() }
    @objc private func jumpFromMenu(_ item: NSMenuItem) {
        guard let value = item.representedObject as? NSValue else { return }
        onSourceRange?(value.rangeValue)
    }
    @objc private func toggleFromMenu(_ item: NSMenuItem) {
        guard let id = item.representedObject as? String else { return }
        onToggle?(id)
    }
    @objc private func focusFromMenu() { onFocus?() }
    @objc private func openLinkedNoteFromMenu(_ item: NSMenuItem) {
        guard let value = item.representedObject as? [String], let target = value.first,
              !target.isEmpty else { return }
        let heading = value.count > 1 && !value[1].isEmpty ? value[1] : nil
        onOpenLink?(target, heading)
    }
    @objc private func exportFromMenu(_ item: NSMenuItem) {
        guard let raw = item.representedObject as? String,
              let format = DiagramExportFormat(rawValue: raw),
              let request = exportRequestProvider?() else { return }
        DiagramExport.presentSavePanel(format: format, request: request, window: window)
    }
    func refreshHoverButtons() { updateTrackingAreas() }
    override func draw(_ dirtyRect: NSRect) {
        let started = ProcessInfo.processInfo.systemUptime
        defer { (superview as? DiagramTextView)?.recordMainWork(since: started) }
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        SceneRenderer.draw(prepared, in: context, highlight: highlightStyle())
        drawLinkHints(in: context)
    }
    /// 双链节点只在标题文字下方画一条极轻的强调色细线，不改动场景或命中区域。
    private func drawLinkHints(in context: CGContext) {
        let hits = prepared.scene.hitRegions.filter { $0.linkTarget != nil }
        guard !hits.isEmpty else { return }
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        context.saveGState()
        context.setStrokeColor(NSColor.controlAccentColor.withAlphaComponent(dark ? 0.62 : 0.50).cgColor)
        context.setLineWidth(1)
        for hit in hits {
            let rect = hit.rect.cgRect.insetBy(dx: -1, dy: -1)
            var firstBaseline: CGFloat?
            for primitive in prepared.scene.primitives {
                guard case let .text(span) = primitive, span.width > 0,
                      rect.contains(span.baseline.cgPoint) else { continue }
                firstBaseline = min(firstBaseline ?? .greatestFiniteMagnitude, span.baseline.y)
            }
            guard let firstBaseline else { continue }
            for primitive in prepared.scene.primitives {
                guard case let .text(span) = primitive, span.width > 0,
                      abs(span.baseline.y - firstBaseline) < 0.5,
                      rect.contains(span.baseline.cgPoint) else { continue }
                context.move(to: CGPoint(x: span.baseline.x, y: span.baseline.y + 2.5))
                context.addLine(to: CGPoint(x: span.baseline.x + span.width, y: span.baseline.y + 2.5))
            }
        }
        context.strokePath()
        context.restoreGState()
    }
    /// 高亮只用淡底叠加，颜色从节点文字色派生；不改动场景或排版结果。
    private func highlightStyle() -> SceneRenderer.Highlight? {
        guard let id = highlightedNodeID,
              let hit = prepared.scene.hitRegions.first(where: { $0.nodeId == id }) else { return nil }
        var color = NSColor.controlAccentColor.cgColor
        let rect = hit.rect.cgRect
        for primitive in prepared.scene.primitives {
            guard case let .text(span) = primitive,
                  rect.insetBy(dx: -3, dy: -3).contains(span.baseline.cgPoint) else { continue }
            color = span.color.cgColor
            break
        }
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        return SceneRenderer.Highlight(rect: rect.insetBy(dx: -6, dy: -4),
                                       color: color.copy(alpha: dark ? 0.18 : 0.10) ?? color,
                                       border: color.copy(alpha: dark ? 0.30 : 0.18) ?? color)
    }
    override func menu(for event: NSEvent) -> NSMenu? {
        let point = convert(event.locationInWindow, from: nil)
        let hit = prepared.topHit(at: point)
        let menu = NSMenu()
        menu.autoenablesItems = false
        if let hit, let target = hit.linkTarget {
            let item = NSMenuItem(title: DiagramExportStrings.openLinkedNote,
                                  action: #selector(openLinkedNoteFromMenu(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = [target, hit.linkHeading ?? ""]
            menu.addItem(item)
        }
        if let range = sourceRange(at: point) {
            let item = NSMenuItem(title: L10n.string("Jump to Source"), action: #selector(jumpFromMenu(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = NSValue(range: range)
            item.isEnabled = onSourceRange != nil
            menu.addItem(item)
        }
        if let hit, hit.canCollapse {
            let item = NSMenuItem(title: hit.collapsed ? L10n.string("Expand") : L10n.string("Collapse"),
                                  action: #selector(toggleFromMenu(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = hit.nodeId
            menu.addItem(item)
        }
        if !menu.items.isEmpty { menu.addItem(.separator()) }
        let export = NSMenuItem(title: DiagramExportStrings.exportDiagram, action: nil, keyEquivalent: "")
        let submenu = NSMenu()
        for format in DiagramExportFormat.allCases {
            let item = NSMenuItem(title: format.menuTitle, action: #selector(exportFromMenu(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = format.rawValue
            submenu.addItem(item)
        }
        export.submenu = submenu
        export.isEnabled = exportRequestProvider != nil
        menu.addItem(export)
        let focus = NSMenuItem(title: L10n.string("Focus Mode"), action: #selector(focusFromMenu), keyEquivalent: "")
        focus.target = self
        focus.isEnabled = onFocus != nil
        menu.addItem(focus)
        return menu
    }
    override func resetCursorRects() {
        for hit in prepared.scene.hitRegions where hit.canCollapse || hit.linkTarget != nil {
            addCursorRect(hit.rect.cgRect, cursor: .pointingHand)
        }
    }
    func sourceRange(at point: CGPoint) -> NSRange? {
        guard prepared.acceptsInteraction else { return nil }
        if let hit = prepared.topHit(at: point, includeContainer: false),
           let range = prepared.sourceRanges[hit.nodeId] { return range }
        if let edge = prepared.edgeRange(at: point, tolerance: 5) { return edge }
        return prepared.topHit(at: point).flatMap { prepared.sourceRanges[$0.nodeId] }
    }
    override func mouseDown(with event: NSEvent) {
        guard prepared.acceptsInteraction else { return }
        let point = convert(event.locationInWindow, from: nil)
        if !focusButton.isHidden, focusButton.frame.contains(point) { return }
        // ⌘-点击优先于折叠与链接：可折叠节点也直接跳到源码。
        if event.clickCount == 1, event.modifierFlags.contains(.command), let range = sourceRange(at: point) {
            let hitRect = prepared.topHit(at: point)?.rect.cgRect ?? CGRect(x: point.x, y: point.y, width: 1, height: 20)
            lastInteractionRectInSelf = hitRect
            defer { lastInteractionRectInSelf = nil }
            onSourceRange?(range)
            return
        }
        let hit = prepared.topHit(at: point)
        if let hit, hit.canCollapse {
            // 可折叠节点严格限定单击折叠；双击不连折两次，也不误切编辑态。
            guard event.clickCount == 1 else { return }
            if event.modifierFlags.contains(.option), let target = hit.linkTarget {
                onOpenLink?(target, hit.linkHeading)
            } else {
                onToggle?(hit.nodeId)
            }
            return
        }
        if let hit, let target = hit.linkTarget {
            // 节点双链严格限定单击打开；双击不重复触发，也不误切编辑态。
            guard event.clickCount == 1 else { return }
            onOpenLink?(target, hit.linkHeading)
            return
        }
        if onSourceRange != nil, let range = sourceRange(at: point) {
            let hitRect = hit?.rect.cgRect ?? CGRect(x: point.x, y: point.y, width: 1, height: 20)
            lastInteractionRectInSelf = hitRect
            defer { lastInteractionRectInSelf = nil }
            onSourceRange?(range)
            return
        }
        if DiagramTextView.isUnmodifiedDoubleClick(event) {
            if canEditSource {
                onEditSource?()
            } else {
                onReadingDoubleClick?()
            }
        }
    }
}

/// Mermaid 画布右上角轻量悬浮胶囊按钮：SF Symbol + 简洁文案，自适应浅 / 深 / 增强对比度与悬停态。
@MainActor
final class DiagramFocusCapsuleButton: NSButton {
    struct VisualStyle: Equatable, Sendable {
        let fill: NSColor
        let border: NSColor
        let borderWidth: CGFloat
        let foreground: NSColor
    }

    static let symbolName = "arrow.up.left.and.arrow.down.right"
    static let preferredHeight: CGFloat = 24
    static let topInset: CGFloat = 10
    static let trailingInset: CGFloat = 10
    private static let horizontalPadding: CGFloat = 9
    private static let iconGap: CGFloat = 4.5
    private static let titleFont = NSFont.systemFont(ofSize: 11.5, weight: .medium)

    private var trackingArea: NSTrackingArea?
    private(set) var isHovered = false {
        didSet { if oldValue != isHovered { needsDisplay = true } }
    }
    private(set) var compactIconOnly = false

    override var isFlipped: Bool { true }

    convenience init(title: String, target: AnyObject?, action: Selector?) {
        self.init(frame: .zero)
        self.title = title
        self.target = target
        self.action = action
        isBordered = false
        focusRingType = .none
        font = Self.titleFont
        toolTip = L10n.string("Focus Mode")
        setAccessibilityRole(.button)
        setAccessibilityLabel(title)
        setAccessibilityTitle(title)
        setAccessibilityHelp(L10n.string("Focus Mode"))
    }

    func preferredSize(forAvailableWidth availableWidth: CGFloat) -> NSSize {
        let textWidth = (title as NSString).size(withAttributes: [.font: Self.titleFont]).width
        let iconWidth: CGFloat = 11
        let fullWidth = ceil(Self.horizontalPadding * 2 + iconWidth + Self.iconGap + textWidth)
        if availableWidth > 0, fullWidth + Self.trailingInset * 2 > availableWidth {
            compactIconOnly = true
            return NSSize(width: 26, height: Self.preferredHeight)
        }
        compactIconOnly = false
        return NSSize(width: max(56, fullWidth), height: Self.preferredHeight)
    }

    nonisolated static func style(
        dark: Bool,
        increasedContrast: Bool,
        hovered: Bool,
        highlighted: Bool
    ) -> VisualStyle {
        if dark {
            if increasedContrast {
                return VisualStyle(
                    fill: ColorMath.oklch(l: highlighted ? 0.34 : (hovered ? 0.27 : 0.20), c: 0.010, h: 260, alpha: 0.97),
                    border: NSColor.white.withAlphaComponent(hovered || highlighted ? 0.78 : 0.56),
                    borderWidth: 1.0,
                    foreground: NSColor.white
                )
            }
            return VisualStyle(
                fill: ColorMath.oklch(l: highlighted ? 0.34 : (hovered ? 0.29 : 0.23), c: highlighted ? 0.020 : 0.010, h: 258, alpha: hovered || highlighted ? 0.94 : 0.84),
                border: NSColor.white.withAlphaComponent(highlighted ? 0.38 : (hovered ? 0.28 : 0.16)),
                borderWidth: 0.5,
                foreground: ColorMath.oklch(l: hovered || highlighted ? 0.96 : 0.87, c: 0.008, h: 260)
            )
        } else {
            if increasedContrast {
                return VisualStyle(
                    fill: NSColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: highlighted ? 0.92 : 0.97),
                    border: NSColor.black.withAlphaComponent(hovered || highlighted ? 0.68 : 0.48),
                    borderWidth: 1.0,
                    foreground: NSColor(srgbRed: 0.10, green: 0.10, blue: 0.12, alpha: 1.0)
                )
            }
            return VisualStyle(
                fill: highlighted
                    ? ColorMath.oklch(l: 0.935, c: 0.016, h: 252, alpha: 0.96)
                    : NSColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: hovered ? 0.96 : 0.86),
                border: hovered || highlighted
                    ? NSColor.controlAccentColor.withAlphaComponent(highlighted ? 0.48 : 0.34)
                    : NSColor.black.withAlphaComponent(0.11),
                borderWidth: 0.5,
                foreground: ColorMath.oklch(l: hovered || highlighted ? 0.20 : 0.34, c: 0.012, h: 255)
            )
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: .pointingHand)
    }

    override func mouseEntered(with event: NSEvent) {
        isHovered = true
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
    }

    override func draw(_ dirtyRect: NSRect) {
        let best = effectiveAppearance.bestMatch(from: [
            .accessibilityHighContrastDarkAqua,
            .accessibilityHighContrastAqua,
            .darkAqua,
            .aqua,
        ])
        let dark = (best == .darkAqua || best == .accessibilityHighContrastDarkAqua)
        let hc = (best == .accessibilityHighContrastAqua || best == .accessibilityHighContrastDarkAqua)
            || NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
        let visual = Self.style(dark: dark, increasedContrast: hc, hovered: isHovered, highlighted: isHighlighted)

        let inset = visual.borderWidth / 2.0
        let pillRect = bounds.insetBy(dx: inset, dy: inset)
        guard pillRect.width > 2, pillRect.height > 2 else { return }
        let radius = pillRect.height / 2.0
        let path = NSBezierPath(roundedRect: pillRect, xRadius: radius, yRadius: radius)

        visual.fill.setFill()
        path.fill()
        visual.border.setStroke()
        path.lineWidth = visual.borderWidth
        path.stroke()

        let symbolConfig = NSImage.SymbolConfiguration(pointSize: 9.8, weight: .medium)
            .applying(NSImage.SymbolConfiguration(paletteColors: [visual.foreground]))
        let icon = NSImage(systemSymbolName: Self.symbolName, accessibilityDescription: title)?
            .withSymbolConfiguration(symbolConfig)

        if compactIconOnly {
            if let icon {
                let iconSize = icon.size
                let origin = NSPoint(
                    x: (bounds.width - iconSize.width) / 2.0,
                    y: (bounds.height - iconSize.height) / 2.0
                )
                icon.draw(in: NSRect(origin: origin, size: iconSize))
            }
            return
        }

        let attrs: [NSAttributedString.Key: Any] = [
            .font: Self.titleFont,
            .foregroundColor: visual.foreground,
        ]
        let attributedTitle = NSAttributedString(string: title, attributes: attrs)
        let titleSize = attributedTitle.size()
        let iconSize = icon?.size ?? NSSize(width: 10, height: 10)
        let totalWidth = iconSize.width + Self.iconGap + titleSize.width
        let startX = max(Self.horizontalPadding - 2, (bounds.width - totalWidth) / 2.0)

        if let icon {
            let iconRect = NSRect(
                x: startX,
                y: (bounds.height - iconSize.height) / 2.0,
                width: iconSize.width,
                height: iconSize.height
            )
            icon.draw(in: iconRect)
        }
        let textRect = NSRect(
            x: startX + iconSize.width + Self.iconGap,
            y: (bounds.height - titleSize.height) / 2.0 - 0.5,
            width: titleSize.width,
            height: titleSize.height
        )
        attributedTitle.draw(in: textRect)
    }
}

private final class DiagramAccessibilityEdge: NSAccessibilityElement {
    let id: UInt64
    private var bounds = CGRect.zero
    private let parentProvider: @MainActor @Sendable () -> DiagramView?
    @MainActor init(id: UInt64, owner: DiagramView) {
        self.id = id
        parentProvider = { [weak owner] in owner }
        super.init()
        setAccessibilityRole(.button)
    }
    func update(label: String, bounds: CGRect) {
        self.bounds = bounds
        setAccessibilityLabel(label)
    }
    override func accessibilityParent() -> Any? {
        let provider = parentProvider
        return MainActor.assumeIsolated { provider() }
    }
    override func accessibilityFrame() -> NSRect {
        let provider = parentProvider
        let rect = bounds
        return MainActor.assumeIsolated {
            guard let owner = provider(), let window = owner.window else { return .zero }
            return window.convertToScreen(owner.convert(rect, to: nil))
        }
    }
    override func accessibilityPerformPress() -> Bool {
        let provider = parentProvider
        let edgeID = id
        return MainActor.assumeIsolated {
            guard let owner = provider(), let range = owner.prepared.edgeRanges[edgeID],
                  owner.prepared.acceptsInteraction, let action = owner.onSourceRange else { return false }
            action(range)
            return true
        }
    }
}

/// 不可变回调将 AppKit 的同步无障碍入口转回主执行器。
private final class DiagramAccessibilityNode: NSAccessibilityElement {
    var hit: DiagramHit
    private let parentProvider: @MainActor @Sendable () -> DiagramView?
    private let frameProvider: @MainActor @Sendable (SceneRect) -> NSRect
    private let press: @MainActor @Sendable (String) -> Bool
    private let jump: @MainActor @Sendable (String) -> Bool
    private let openLink: @MainActor @Sendable (String) -> Bool
    @MainActor init(hit: DiagramHit, owner: DiagramView) {
        self.hit = hit
        parentProvider = { [weak owner] in owner }
        frameProvider = { [weak owner] rect in
            guard let owner, let window = owner.window else { return .zero }
            return window.convertToScreen(owner.convert(rect.cgRect, to: nil))
        }
        press = { [weak owner] id in
            guard let owner, owner.prepared.acceptsInteraction else { return false }
            if let hit = owner.prepared.scene.hitRegions.first(where: { $0.nodeId == id }) {
                if hit.canCollapse {
                    owner.onToggle?(id)
                    return true
                }
                if let target = hit.linkTarget, let action = owner.onOpenLink {
                    action(target, hit.linkHeading)
                    return true
                }
            }
            if let range = owner.prepared.sourceRanges[id], owner.onSourceRange != nil {
                owner.onSourceRange?(range)
                return true
            }
            return false
        }
        jump = { [weak owner] id in
            guard let owner, owner.prepared.acceptsInteraction,
                  let range = owner.prepared.sourceRanges[id], let action = owner.onSourceRange else { return false }
            action(range)
            return true
        }
        openLink = { [weak owner] id in
            guard let owner, owner.prepared.acceptsInteraction,
                  let hit = owner.prepared.scene.hitRegions.first(where: { $0.nodeId == id }),
                  let target = hit.linkTarget, let action = owner.onOpenLink else { return false }
            action(target, hit.linkHeading)
            return true
        }
        super.init()
        update(hit)
    }
    func update(_ hit: DiagramHit) {
        let changed = self.hit.collapsed != hit.collapsed
        self.hit = hit
        setAccessibilityRole(hit.canCollapse ? .disclosureTriangle : .staticText)
        setAccessibilityLabel(hit.accessibilityLabel)
        setAccessibilityHelp(hit.linkTarget == nil ? nil : DiagramExportStrings.openLinkedNote)
        if hit.canCollapse { setAccessibilityValue(hit.collapsed ? 0 : 1) }
        if changed { NSAccessibility.post(element: self, notification: .valueChanged) }
    }
    override func accessibilityParent() -> Any? {
        let provider = parentProvider
        return MainActor.assumeIsolated { provider() }
    }
    override func accessibilityFrame() -> NSRect {
        let provider = frameProvider
        let rect = hit.rect
        return MainActor.assumeIsolated { provider(rect) }
    }
    override func isAccessibilityExpanded() -> Bool { !hit.collapsed }
    override func accessibilityPerformPress() -> Bool {
        let action = press
        let id = hit.nodeId
        return MainActor.assumeIsolated { action(id) }
    }
    override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        if selector == #selector(isAccessibilityExpanded) { return hit.canCollapse }
        if selector == #selector(accessibilityPerformPress) { return true }
        if selector == #selector(accessibilityCustomActions) { return true }
        return super.isAccessibilitySelectorAllowed(selector)
    }
    override func accessibilityCustomActions() -> [NSAccessibilityCustomAction]? {
        let jumpAction = jump
        let linkAction = openLink
        let id = hit.nodeId
        var actions = [NSAccessibilityCustomAction(name: L10n.string("Jump to Source")) {
            MainActor.assumeIsolated { jumpAction(id) }
        }]
        if hit.linkTarget != nil {
            actions.insert(NSAccessibilityCustomAction(name: DiagramExportStrings.openLinkedNote) {
                MainActor.assumeIsolated { linkAction(id) }
            }, at: 0)
        }
        return actions
    }
}
