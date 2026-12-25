import AppKit
import SwiftUI

// MARK: - 共享 macOS 27 Liquid Glass 表面与无障碍不透明回退

/// 共享 SwiftUI 液态玻璃表面修饰器：
/// - 标准态直接采用 macOS 27 原生 `.glassEffect(...)`，不叠底色、不叠双黑影；
/// - 开启“降低透明度”或“增强对比度”时自动切换为清晰 `1 pt` 描边的不透明语义表面。
struct ChromeGlassSurfaceModifier<S: InsettableShape>: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.sidebarContrastOverride) private var contrastOverride

    let shape: S
    var interactive: Bool = false
    var drawsBorder: Bool = true
    var darkOverride: Bool? = nil
    var increasedContrastOverride: Bool? = nil
    var reduceTransparencyOverride: Bool? = nil

    var usesOpaqueFallback: Bool {
        let increased = increasedContrastOverride ?? (contrast == .increased || contrastOverride)
        let reduced = reduceTransparencyOverride ?? reduceTransparency
        return increased || reduced
    }

    func body(content: Content) -> some View {
        let dark = darkOverride ?? (colorScheme == .dark)
        let increased = increasedContrastOverride ?? (contrast == .increased || contrastOverride)
        let reduced = reduceTransparencyOverride ?? reduceTransparency
        let fallback = increased || reduced

        if fallback {
            content
                .background(
                    ChromePalette.opaqueFloatingSurface(dark: dark, increasedContrast: increased),
                    in: shape
                )
                .overlay {
                    shape.strokeBorder(
                        ChromePalette.floatingSurfaceBorder(dark: dark, increasedContrast: true),
                        lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                    )
                }
        } else {
            content
                .glassEffect(interactive ? .regular.interactive() : .regular, in: shape)
                .overlay {
                    if drawsBorder {
                        shape.strokeBorder(
                            ChromePalette.floatingSurfaceBorder(dark: dark, increasedContrast: false),
                            lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: false)
                        )
                    }
                }
        }
    }
}

extension View {
    func chromeGlassSurface<S: InsettableShape>(
        in shape: S,
        interactive: Bool = false,
        drawsBorder: Bool = true,
        darkOverride: Bool? = nil,
        increasedContrastOverride: Bool? = nil,
        reduceTransparencyOverride: Bool? = nil
    ) -> some View {
        modifier(
            ChromeGlassSurfaceModifier(
                shape: shape,
                interactive: interactive,
                drawsBorder: drawsBorder,
                darkOverride: darkOverride,
                increasedContrastOverride: increasedContrastOverride,
                reduceTransparencyOverride: reduceTransparencyOverride
            )
        )
    }
}

/// AppKit 原生 `NSGlassEffectView` 悬浮条容器（无手写黑影）：
/// 自动监听 `NSWorkspace.accessibilityDisplayOptionsDidChangeNotification` 与外观变化，
/// 在“降低透明度”或高对比度下无缝切为不透明语义表面 + `1 pt` 细边。
@MainActor
class ChromeGlassFloatingBar: NSView {
    #if DEBUG
    static var reduceTransparencyOverrideForTesting: Bool?
    static var increasedContrastOverrideForTesting: Bool?
    #endif

    final class FlippedContentView: NSView {
        override var isFlipped: Bool { true }
    }

    let glassView = NSGlassEffectView()
    let barContentView = FlippedContentView()
    nonisolated(unsafe) private var accessibilityObserver: NSObjectProtocol?
    var barCornerRadius: CGFloat {
        didSet {
            if abs(oldValue - barCornerRadius) > 0.1 {
                updateSurfaceStyle()
            }
        }
    }

    override var isFlipped: Bool { true }

    var isUsingOpaqueFallback: Bool {
        Self.resolveAccessibilityState(for: effectiveAppearance).usesOpaqueFallback
    }

    init(cornerRadius: CGFloat, frame frameRect: NSRect = .zero) {
        self.barCornerRadius = cornerRadius
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = true

        glassView.style = .regular
        glassView.tintColor = nil
        glassView.cornerRadius = cornerRadius
        glassView.autoresizingMask = [.width, .height]
        glassView.frame = bounds
        addSubview(glassView)

        barContentView.autoresizingMask = [.width, .height]
        barContentView.frame = bounds
        glassView.contentView = barContentView

        accessibilityObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.updateSurfaceStyle() }
        }
        updateSurfaceStyle()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    deinit {
        if let accessibilityObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(accessibilityObserver)
        }
    }

    override func layout() {
        super.layout()
        glassView.frame = bounds
        if barContentView.superview === self {
            barContentView.frame = bounds
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateSurfaceStyle()
    }

    func updateSurfaceStyle() {
        let state = Self.resolveAccessibilityState(for: effectiveAppearance)
        effectiveAppearance.performAsCurrentDrawingAppearance {
            glassView.cornerRadius = barCornerRadius
            layer?.cornerRadius = barCornerRadius
            if state.usesOpaqueFallback {
                if glassView.contentView === barContentView {
                    glassView.contentView = nil
                }
                glassView.isHidden = true
                if barContentView.superview !== self {
                    barContentView.frame = bounds
                    addSubview(barContentView)
                }
                layer?.backgroundColor = ChromePalette.nsOpaqueFloatingSurface(
                    dark: state.dark,
                    increasedContrast: state.increasedContrast
                ).cgColor
                layer?.borderWidth = ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                layer?.borderColor = ChromePalette.nsFloatingSurfaceBorder(
                    dark: state.dark,
                    increasedContrast: true
                ).cgColor
            } else {
                glassView.isHidden = false
                if glassView.contentView !== barContentView {
                    barContentView.removeFromSuperview()
                    barContentView.frame = glassView.bounds
                    glassView.contentView = barContentView
                }
                layer?.backgroundColor = NSColor.clear.cgColor
                layer?.borderWidth = 0
                layer?.borderColor = nil
            }
        }
    }

    private static func resolveAccessibilityState(for appearance: NSAppearance) -> (dark: Bool, increasedContrast: Bool, usesOpaqueFallback: Bool) {
        let match = appearance.bestMatch(from: [.accessibilityHighContrastDarkAqua, .accessibilityHighContrastAqua, .darkAqua, .aqua])
        let dark = match == .darkAqua || match == .accessibilityHighContrastDarkAqua
        let appearanceHC = match == .accessibilityHighContrastAqua || match == .accessibilityHighContrastDarkAqua
        let systemHC = NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast || appearanceHC
        let systemReduce = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        #if DEBUG
        let increased = increasedContrastOverrideForTesting ?? systemHC
        let reduced = reduceTransparencyOverrideForTesting ?? systemReduce
        #else
        let increased = systemHC
        let reduced = systemReduce
        #endif
        return (dark, increased, increased || reduced)
    }
}

// MARK: - 共享 UI 原语（搜索框、提示横幅、空状态、悬停胶囊、设置分组卡片）

/// 统一搜索输入原语：单层 `ChromeInputSlot` + 放大镜图标 + 清除按钮，消除多处面板重复组装与双倍内边距。
struct ChromeSearchField<Input: View>: View {
    let focused: Bool
    let isEmpty: Bool
    var iconSize: CGFloat = 12
    var clearHelp: String = L10n.string("Clear search")
    let onClear: () -> Void
    @ViewBuilder let input: () -> Input

    var body: some View {
        ChromeInputSlot(focused: focused) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: iconSize, weight: .medium))
                    .foregroundStyle(.secondary)
                input()
                if !isEmpty {
                    Button(action: onClear) {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: iconSize))
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .help(clearHelp)
                    .accessibilityLabel(clearHelp)
                }
            }
        }
    }
}

/// 统一状态与反馈横幅：支持普通提示、警告与错误语义色，统一圆角与可关闭入口。
struct ChromeNoticeBanner<Actions: View>: View {
    enum Tone {
        case info
        case warning
        case error
    }

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    let message: String
    var tone: Tone = .info
    var symbol: String? = nil
    var textSelectable: Bool = false
    var onDismiss: (() -> Void)? = nil
    @ViewBuilder let actions: () -> Actions

    init(
        message: String,
        tone: Tone = .info,
        symbol: String? = nil,
        textSelectable: Bool = false,
        onDismiss: (() -> Void)? = nil,
        @ViewBuilder actions: @escaping () -> Actions
    ) {
        self.message = message
        self.tone = tone
        self.symbol = symbol
        self.textSelectable = textSelectable
        self.onDismiss = onDismiss
        self.actions = actions
    }

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let shape = RoundedRectangle(cornerRadius: ChromeMetrics.rowRadius, style: .continuous)
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 6) {
                if let resolvedSymbol {
                    Image(systemName: resolvedSymbol)
                        .font(.caption2)
                        .foregroundStyle(iconColor)
                        .padding(.top, 1)
                }
                bannerText
                    .font(.caption2)
                    .foregroundStyle(textColor)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let onDismiss {
                    Button(action: onDismiss) {
                        Image(systemName: "xmark")
                            .font(.system(size: 9.5, weight: .semibold))
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .help(L10n.string("Dismiss"))
                    .accessibilityLabel(L10n.string("Dismiss"))
                }
            }
            actions()
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(backgroundFill(dark: dark, increased: increased), in: shape)
    }

    @ViewBuilder
    private var bannerText: some View {
        if textSelectable {
            Text(message).textSelection(.enabled)
        } else {
            Text(message)
        }
    }

    private var resolvedSymbol: String? {
        if let symbol { return symbol }
        switch tone {
        case .info: return nil
        case .warning: return "exclamationmark.triangle"
        case .error: return "exclamationmark.triangle"
        }
    }

    private var iconColor: Color {
        switch tone {
        case .info: return .secondary
        case .warning: return .orange
        case .error: return .red
        }
    }

    private var textColor: Color {
        switch tone {
        case .info: return .secondary
        case .warning: return .orange
        case .error: return .red
        }
    }

    private func backgroundFill(dark: Bool, increased: Bool) -> Color {
        switch tone {
        case .info:
            return ChromePalette.noticeInfoFill(increasedContrast: increased)
        case .warning:
            return ChromePalette.noticeWarningFill(dark: dark)
        case .error:
            return ChromePalette.noticeErrorFill(dark: dark)
        }
    }
}

extension ChromeNoticeBanner where Actions == EmptyView {
    init(
        message: String,
        tone: Tone = .info,
        symbol: String? = nil,
        textSelectable: Bool = false,
        onDismiss: (() -> Void)? = nil
    ) {
        self.init(
            message: message,
            tone: tone,
            symbol: symbol,
            textSelectable: textSelectable,
            onDismiss: onDismiss,
            actions: { EmptyView() }
        )
    }
}

/// 统一面板空状态原语：居中排布，支持可选图标、主标题、副说明与动作按钮。
struct ChromeEmptyState<Actions: View>: View {
    var symbol: String? = nil
    let title: String
    var hint: String? = nil
    var emphasized: Bool = false
    let actions: Actions

    init(
        symbol: String? = nil,
        title: String,
        hint: String? = nil,
        emphasized: Bool = false,
        @ViewBuilder actions: () -> Actions
    ) {
        self.symbol = symbol
        self.title = title
        self.hint = hint
        self.emphasized = emphasized
        self.actions = actions()
    }

    var body: some View {
        VStack(spacing: 8) {
            if let symbol {
                Image(systemName: symbol)
                    .font(.title2)
                    .foregroundStyle(.tertiary)
            }
            Text(title)
                .font(emphasized ? .callout.weight(.medium) : .callout)
                .foregroundStyle(emphasized ? .primary : .secondary)
                .multilineTextAlignment(.center)
            if let hint {
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            actions
        }
        .padding(.horizontal, 18)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

extension ChromeEmptyState where Actions == EmptyView {
    init(symbol: String? = nil, title: String, hint: String? = nil, emphasized: Bool = false) {
        self.init(symbol: symbol, title: title, hint: hint, emphasized: emphasized, actions: { EmptyView() })
    }
}

/// 统一自管理悬停态的胶囊/圆形控件外壳，消除业务面板中散落的 `@State *Hovered` 样板。
struct ChromeHoverPill<S: Shape, Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let shape: S
    var activeFill: Color? = nil
    @ViewBuilder let content: (Bool) -> Content
    @State private var hovered = false

    init(
        in shape: S = Capsule(),
        activeFill: Color? = nil,
        @ViewBuilder content: @escaping (Bool) -> Content
    ) {
        self.shape = shape
        self.activeFill = activeFill
        self.content = content
    }

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let fill = activeFill ?? ChromePalette.agentControlHoverFill(dark: dark, increasedContrast: increased)
        content(hovered)
            .background(hovered ? fill : .clear, in: shape)
            .contentShape(shape)
            .onHover { hovered = $0 }
    }
}

/// 统一设置页分组卡片：单一连续圆角、语义底色与细描边令牌。
struct SettingsCard<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    var padding: CGFloat = 0
    @ViewBuilder let content: () -> Content

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let shape = RoundedRectangle(cornerRadius: ChromeMetrics.settingsCardRadius, style: .continuous)
        content()
            .padding(padding)
            .background(ChromePalette.settingsCardFill(dark: dark, increasedContrast: increased), in: shape)
            .clipShape(shape)
            .overlay(
                shape.strokeBorder(
                    ChromePalette.settingsCardBorder(dark: dark, increasedContrast: increased),
                    lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: increased)
                )
            )
    }
}

// MARK: - 共享工具栏右键命中路由与窗口最小高度校正

@MainActor
protocol ToolbarSecondaryClickTarget: NSView {
    var secondaryClickPriority: Int { get }
    var acceptsControlLeftClick: Bool { get }
    func matchesSecondaryClick(at locationInWindow: NSPoint, in eventWindow: NSWindow) -> Bool
    func handleSecondaryClick(_ event: NSEvent)
}

/// 单一进程级顶栏右键/Control+左键路由：合并原 `RegionView` 与 `TabDrag` 两套重复 `localMonitor` 与几何命中代码。
@MainActor
enum ToolbarSecondaryClickRouter {
    private static let targets = NSHashTable<NSView>.weakObjects()
    private static var monitor: Any?

    static func register(_ view: some ToolbarSecondaryClickTarget) {
        ensureMonitor()
        targets.add(view)
    }

    static func unregister(_ view: NSView) {
        targets.remove(view)
    }

    static func isSecondaryClickEvent(_ event: NSEvent, allowControlLeft: Bool) -> Bool {
        if event.type == .rightMouseDown { return true }
        return allowControlLeft && event.type == .leftMouseDown && event.modifierFlags.contains(.control)
    }

    /// 共享 AppKit 几何命中判定：同窗口、可见、`bounds ∩ visibleRect` 包含事件点，再经根视图 `hitTest` 校验防跨区吞并。
    static func matchesGeometry(
        of view: NSView,
        at locationInWindow: NSPoint,
        in eventWindow: NSWindow,
        quickOpenBlocked: Bool,
        enclosingHost: NSView? = nil,
        allowAncestorHit: Bool = false
    ) -> Bool {
        guard !quickOpenBlocked,
              let viewWindow = view.window,
              viewWindow === eventWindow,
              !view.isHiddenOrHasHiddenAncestor,
              view.alphaValue > 0.001,
              !view.bounds.isEmpty else { return false }
        let visible = view.visibleRect
        guard !visible.isEmpty else { return false }
        let hitRect = view.bounds.intersection(visible)
        guard !hitRect.isEmpty else { return false }
        let localPoint = view.convert(locationInWindow, from: nil)
        guard hitRect.contains(localPoint) else { return false }
        var rootView: NSView = view
        while let parent = rootView.superview { rootView = parent }
        guard let hit = rootView.hitTest(locationInWindow) else { return false }
        if hit === view || hit.isDescendant(of: view) {
            return true
        }
        if let enclosingHost, hit === enclosingHost || hit.isDescendant(of: enclosingHost) {
            return true
        }
        if allowAncestorHit {
            return view.isDescendant(of: hit) && hit !== rootView
        }
        return false
    }

    static func target<T: ToolbarSecondaryClickTarget>(
        of type: T.Type,
        for event: NSEvent,
        where predicate: (T) -> Bool = { _ in true }
    ) -> T? {
        guard let eventWindow = event.window else { return nil }
        for candidate in targets.allObjects {
            guard let typed = candidate as? T,
                  predicate(typed),
                  isSecondaryClickEvent(event, allowControlLeft: typed.acceptsControlLeftClick),
                  typed.matchesSecondaryClick(at: event.locationInWindow, in: eventWindow) else {
                continue
            }
            return typed
        }
        return nil
    }

    private static func ensureMonitor() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.rightMouseDown, .leftMouseDown]) { event in
            guard let eventWindow = event.window else { return event }
            let registered = targets.allObjects
                .compactMap { $0 as? any ToolbarSecondaryClickTarget }
                .sorted { $0.secondaryClickPriority > $1.secondaryClickPriority }
            for target in registered {
                guard isSecondaryClickEvent(event, allowControlLeft: target.acceptsControlLeftClick),
                      target.matchesSecondaryClick(at: event.locationInWindow, in: eventWindow) else {
                    continue
                }
                target.handleSecondaryClick(event)
                return nil
            }
            return event
        }
    }
}

extension NSWindow {
    /// 统一工具栏窗口最小尺寸校正（主窗与单文件轻量窗共用）：抵消 AppKit 回读统一工具栏高度的偏移。
    @MainActor
    func applyUnifiedToolbarMinSize(_ target: NSSize) {
        guard minSize != target else { return }
        minSize = target
        let extraHeight = minSize.height - target.height
        if extraHeight > 0 {
            minSize = NSSize(width: target.width, height: target.height - extraHeight)
        }
    }
}
