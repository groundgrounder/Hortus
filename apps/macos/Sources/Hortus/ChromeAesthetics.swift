import AppKit
import HortusCore
import SwiftUI

extension EnvironmentValues {
    @Entry var sidebarContrastOverride = false
}

/// M19b macOS 壳层与次级面板统一视觉设计令牌：
/// - 统一圆角体系（16 pt 大悬浮容器 / 12 pt 轻量气泡 / 6–7 pt 列表行与紧凑控件）；
/// - 统一浅色 / 深色 / 增强对比度三态柔和选中态、悬停态、微描边与输入槽；
/// - 与 `ContentAesthetics.swift` 同源的 OKLCH / WCAG 2.1 搜索命中高亮色板；
/// - Quick Open 紧凑自适应结果列表高度计算。

enum ChromeMetrics {
    /// 大悬浮容器连续圆角（侧栏 `GroupView`、Quick Open 浮层）。
    nonisolated static let floatingSurfaceRadius: CGFloat = 16.0
    /// 轻量气泡弹窗连续圆角（`[[` 双链补全浮窗）。
    nonisolated static let popoverRadius: CGFloat = 12.0
    /// 搜索分组卡片等内嵌次级分组容器圆角。
    nonisolated static let groupCardRadius: CGFloat = 10.0
    /// 设置页分组卡片连续圆角。
    nonisolated static let settingsCardRadius: CGFloat = 11.0
    /// 悬浮提示胶囊 / 状态遮罩圆角。
    nonisolated static let floatingPillRadius: CGFloat = 14.0
    /// 内容卡片连续圆角（嵌入卡片、小地图等）。
    nonisolated static let cardCornerRadius: CGFloat = 8.0
    /// 列表项 / 菜单行 / 胶囊按钮统一连续圆角（6–8 pt 区间）。
    nonisolated static let rowRadius: CGFloat = 7.0
    /// 紧凑气泡内列表行与轻量输入按钮圆角。
    nonisolated static let compactRowRadius: CGFloat = 6.0
    /// 表格悬浮操作条按钮圆角。
    nonisolated static let tableBarButtonRadius: CGFloat = 4.0
    /// 紧凑搜索输入槽与工具图标按钮圆角。
    nonisolated static let controlRadius: CGFloat = 7.0
    /// 侧栏标签与紧凑按钮视觉高度基准。
    nonisolated static let tabItemHeight: CGFloat = 26.0
    /// 顶栏单层液态玻璃全胶囊与圆钮统一高度（对齐 macOS 27 原生 NSToolbar 36 pt 液态玻璃光学高度）。
    nonisolated static let topbarTabHeight: CGFloat = 36.0
    nonisolated static let toolbarSymbolSize: CGFloat = 14.0
    nonisolated static let toolbarSwitcherItemWidth: CGFloat = 34
    nonisolated static let toolbarSwitcherItemHeight: CGFloat = 30
    nonisolated static let panelButtonSize: CGFloat = 26
    nonisolated static let panelSymbolSize: CGFloat = 14
    /// 顶栏单标签居中胶囊最小/最大宽度。
    nonisolated static let topbarSingleTabMinWidth: CGFloat = 180.0
    nonisolated static let topbarSingleTabMaxWidth: CGFloat = 340.0
    /// 顶栏多标签统一液态玻璃轨道内边距、内浮胶囊高度（外轨 36 pt 内上下各留 3 pt）与标签间距。
    nonisolated static let topbarRailHorizontalPadding: CGFloat = 3.0
    nonisolated static let topbarRailTabHeight: CGFloat = 30.0
    nonisolated static let topbarRailTabSpacing: CGFloat = 2.0
    nonisolated static let topbarMultiTabMinReadableWidth: CGFloat = 56.0
    nonisolated static let topbarMultiTabMaxWidth: CGFloat = 240.0
    /// 侧栏树项与大纲项统一柔和胶囊圆角（对齐 Apple 邮件 macOS 27 侧栏 8 pt 连续圆角）。
    nonisolated static let sidebarRowRadius: CGFloat = 8.0
    /// 细描边线宽（增强对比度下略微加粗确保边界清晰）。
    nonisolated static func hairlineBorderWidth(increasedContrast: Bool) -> CGFloat {
        increasedContrast ? 1.0 : 0.5
    }
    /// 侧栏与正文列间主结构细缝线宽（深色模式采用苹果邮件同款 1 pt 沉稳暗缝，浅色模式保持 0.5 pt 发丝线）。
    nonisolated static func paneSeamWidth(dark: Bool, increasedContrast: Bool) -> CGFloat {
        (dark || increasedContrast) ? 1.0 : 0.5
    }
}

enum ChromePalette {
    /// 全面板统一列表选中态底色（与 `OutlinePanel` 协调的柔和强调色胶囊）。
    nonisolated static func rowSelectionFill(increasedContrast: Bool) -> Color {
        Color.accentColor.opacity(increasedContrast ? 0.24 : 0.14)
    }

    /// 增强对比度下的选中行清晰描边，标准态保持克制无重框。
    nonisolated static func rowSelectionBorder(increasedContrast: Bool) -> Color {
        increasedContrast ? Color.accentColor.opacity(0.72) : .clear
    }

    /// 全面板统一克制悬停态底色。
    nonisolated static func rowHoverFill(increasedContrast: Bool) -> Color {
        Color.primary.opacity(increasedContrast ? 0.11 : 0.05)
    }

    /// 列表行组合背景色（选中优先于悬停）。
    nonisolated static func rowBackground(selected: Bool, hovered: Bool, increasedContrast: Bool) -> Color {
        if selected { return rowSelectionFill(increasedContrast: increasedContrast) }
        if hovered { return rowHoverFill(increasedContrast: increasedContrast) }
        return .clear
    }

    /// 顶栏工具标签与图标按钮悬停态底色。
    nonisolated static func controlHoverFill(increasedContrast: Bool) -> Color {
        Color.primary.opacity(increasedContrast ? 0.14 : 0.06)
    }

    /// 搜索 / 标签过滤输入槽柔和背景。
    nonisolated static func inputFieldFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.12 : 0.075)
        }
        return Color.black.opacity(increasedContrast ? 0.075 : 0.045)
    }

    /// 搜索 / 标签过滤输入槽描边（聚焦时极淡强调描边，告别原生粗蓝焦点框）。
    nonisolated static func inputFieldBorder(focused: Bool, increasedContrast: Bool) -> Color {
        if focused {
            return Color.accentColor.opacity(increasedContrast ? 0.88 : 0.48)
        }
        return Color.primary.opacity(increasedContrast ? 0.34 : 0.11)
    }

    /// 浮层与弹窗外沿 0.5 pt 细腻描边。
    nonisolated static func floatingSurfaceBorder(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.38 : 0.15)
        }
        return Color.black.opacity(increasedContrast ? 0.32 : 0.09)
    }

    nonisolated static func nsFloatingSurfaceBorder(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return NSColor.white.withAlphaComponent(increasedContrast ? 0.42 : 0.16)
        }
        return NSColor.black.withAlphaComponent(increasedContrast ? 0.34 : 0.10)
    }

    /// 降低透明度或增强对比度下的不透明语义悬浮表面底色（Liquid Glass 无障碍回退与侧栏内不透明浮层共用）。
    nonisolated static func nsOpaqueFloatingSurface(dark: Bool, increasedContrast: Bool) -> NSColor {
        nsSidebarSurface(dark: dark, increasedContrast: increasedContrast)
    }

    nonisolated static func opaqueFloatingSurface(dark: Bool, increasedContrast: Bool) -> Color {
        Color(nsColor: nsOpaqueFloatingSurface(dark: dark, increasedContrast: increasedContrast))
    }

    /// 设置页分组卡片语义底色与描边。
    nonisolated static func settingsCardFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.08 : 0.055)
        }
        return Color(nsColor: .controlBackgroundColor)
    }

    nonisolated static func settingsCardBorder(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.24 : 0.09)
        }
        return Color.black.opacity(increasedContrast ? 0.24 : 0.08)
    }

    /// 提示与错误横幅语义底色。
    nonisolated static func noticeInfoFill(increasedContrast: Bool) -> Color {
        badgeFill(increasedContrast: increasedContrast)
    }

    nonisolated static func noticeWarningFill(dark: Bool) -> Color {
        Color.orange.opacity(dark ? 0.16 : 0.10)
    }

    nonisolated static func noticeErrorFill(dark: Bool) -> Color {
        Color.red.opacity(dark ? 0.16 : 0.08)
    }

    /// Quick Open 全窗背景压暗遮罩。
    nonisolated static func quickOpenScrim(dark: Bool) -> Color {
        Color.black.opacity(dark ? 0.24 : 0.11)
    }

    /// 底部格式栏浅/深语义底色（与编辑正文及侧栏协调）。
    nonisolated static func formatToolbarSurface(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return increasedContrast
                ? Color(red: 0.141, green: 0.149, blue: 0.169)
                : Color(red: 0.125, green: 0.133, blue: 0.149)
        }
        return increasedContrast
            ? Color(red: 0.961, green: 0.965, blue: 0.976)
            : Color(red: 0.980, green: 0.982, blue: 0.988)
    }

    /// 文件树独立 Mermaid 图标克制语义青色（浅/深/高对比度自适应）。
    nonisolated static let nsFileTreeDiagramTint = NSColor(name: nil) { appearance in
        let match = appearance.bestMatch(from: [.accessibilityHighContrastDarkAqua, .accessibilityHighContrastAqua, .darkAqua, .aqua])
        switch match {
        case .accessibilityHighContrastAqua:
            return NSColor(srgbRed: 0.02, green: 0.37, blue: 0.34, alpha: 1)
        case .accessibilityHighContrastDarkAqua:
            return NSColor(srgbRed: 0.44, green: 0.94, blue: 0.85, alpha: 1)
        case .darkAqua:
            return NSColor(srgbRed: 45.0 / 255, green: 212.0 / 255, blue: 191.0 / 255, alpha: 1)
        default:
            return NSColor(srgbRed: 13.0 / 255, green: 148.0 / 255, blue: 136.0 / 255, alpha: 1)
        }
    }

    /// 极淡呼吸分隔线。
    nonisolated static func subtleDivider(increasedContrast: Bool) -> Color {
        Color.primary.opacity(increasedContrast ? 0.26 : 0.08)
    }

    /// 计数 / 行号微胶囊底色。
    nonisolated static func badgeFill(increasedContrast: Bool) -> Color {
        Color.primary.opacity(increasedContrast ? 0.15 : 0.065)
    }

    /// 搜索结果单篇笔记分组的极轻层次底色。
    nonisolated static func groupCardFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.08 : 0.04)
        }
        return Color.black.opacity(increasedContrast ? 0.05 : 0.025)
    }

    /// 搜索结果分组卡片细腻描边。
    nonisolated static func groupCardBorder(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.24 : 0.08)
        }
        return Color.black.opacity(increasedContrast ? 0.22 : 0.065)
    }

    // MARK: - M22 macOS 27 贴边侧栏、全胶囊分段条与单层顶栏标签色板

    /// 左右贴边贯通侧栏表面底色（与纯白/深炭正文形成柔和干净的层次差）。
    nonisolated static func nsSidebarSurface(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return increasedContrast
                ? NSColor(srgbRed: 0.157, green: 0.169, blue: 0.196, alpha: 1.0)
                : NSColor(srgbRed: 0.137, green: 0.145, blue: 0.165, alpha: 1.0)
        }
        return increasedContrast
            ? NSColor(srgbRed: 0.933, green: 0.941, blue: 0.961, alpha: 1.0)
            : NSColor(srgbRed: 0.957, green: 0.961, blue: 0.973, alpha: 1.0)
    }

    nonisolated static func sidebarSurface(dark: Bool, increasedContrast: Bool) -> Color {
        Color(nsColor: nsSidebarSurface(dark: dark, increasedContrast: increasedContrast))
    }

    /// 侧栏与正文列间的主结构分隔线：
    /// 暗色模式采用苹果邮件同款深黑细缝（#070709 级沉稳暗缝，告别亮白竖线），增强对比度保持高可读边界；
    /// 浅色模式保持细腻柔和发丝线。
    nonisolated static func nsChromeHairline(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return increasedContrast
                ? NSColor(srgbRed: 0.36, green: 0.37, blue: 0.40, alpha: 1.0)
                : NSColor(srgbRed: 0.027, green: 0.027, blue: 0.035, alpha: 0.92)
        }
        return NSColor(srgbRed: 0.059, green: 0.090, blue: 0.165, alpha: increasedContrast ? 0.28 : 0.10)
    }

    nonisolated static func chromeHairline(dark: Bool, increasedContrast: Bool) -> Color {
        Color(nsColor: nsChromeHairline(dark: dark, increasedContrast: increasedContrast))
    }

    /// 顶栏纯图标工具切换玻璃胶囊内激活项的柔和玻璃高亮底色（仿 Finder 视图切换组）。
    nonisolated static func toolbarSegmentActiveFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.24 : 0.16)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.18 : 0.09)
    }

    /// 顶栏纯图标工具切换玻璃胶囊内非激活项的悬停底色。
    nonisolated static func toolbarSegmentHoverFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.12 : 0.07)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.10 : 0.05)
    }

    /// 顶栏多标签统一液态玻璃外轨内，激活标签的柔和内浮胶囊填充。
    nonisolated static func topbarRailActiveTabFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.24 : 0.165)
        }
        return Color.white.opacity(increasedContrast ? 0.98 : 0.95)
    }

    /// 多栏模式下非焦点分栏激活标签的柔和弱化内浮填充。
    nonisolated static func topbarUnfocusedActiveTabFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.14 : 0.08)
        }
        return Color.white.opacity(increasedContrast ? 0.78 : 0.58)
    }

    /// 多栏模式下焦点分栏玻璃标签轨的轻强调色描边。
    nonisolated static func topbarFocusedPaneBorder(
        dark: Bool,
        increasedContrast: Bool,
        windowActive: Bool
    ) -> Color {
        let base: Double = increasedContrast ? 0.55 : (dark ? 0.30 : 0.24)
        let factor = toolbarActiveAccentOpacity(windowActive: windowActive, increasedContrast: increasedContrast)
        return Color.accentColor.opacity(base * factor)
    }

    /// 多栏模式下非焦点分栏标签轨整体柔化不透明度（保持增强对比度清晰可读）。
    nonisolated static func topbarUnfocusedPaneOpacity(increasedContrast: Bool) -> Double {
        increasedContrast ? 0.82 : 0.68
    }

    /// 多栏焦点栏激活标签标题前的 5.5 pt 强调色焦点圆点矢量图（随外观与失焦态统一变暗）。
    nonisolated static func focusDotImage(windowActive: Bool, increasedContrast: Bool) -> NSImage {
        let diameter: CGFloat = 5.5
        let size = NSSize(width: 7.5, height: 10.0)
        let tint = nsToolbarActiveAccentTint(
            active: true,
            windowActive: windowActive,
            increasedContrast: increasedContrast
        ) ?? .controlAccentColor
        let image = NSImage(size: size, flipped: false) { _ in
            tint.setFill()
            let rect = NSRect(
                x: 0.5,
                y: (size.height - diameter) / 2,
                width: diameter,
                height: diameter
            )
            NSBezierPath(ovalIn: rect).fill()
            return true
        }
        image.isTemplate = false
        return image
    }

    /// 顶栏多标签轨道内激活标签的细腻微描边。
    nonisolated static func topbarRailActiveTabBorder(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.42 : 0.16)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.34 : 0.07)
    }

    /// 顶栏多标签轨道内激活标签的轻柔投影。
    nonisolated static func topbarRailActiveTabShadow(dark: Bool) -> Color {
        if dark {
            return Color.black.opacity(0.24)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(0.09)
    }

    /// 顶栏激活标签在增强对比度或降级表面下的柔和胶囊填充。
    nonisolated static func topbarActiveTabFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.19 : 0.115)
        }
        return Color.white.opacity(increasedContrast ? 0.98 : 0.92)
    }

    /// 顶栏激活标签细腻描边（标准态极淡，增强对比度清晰可见）。
    nonisolated static func topbarActiveTabBorder(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.42 : 0.14)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.34 : 0.10)
    }

    /// 顶栏非激活标签悬停态柔和胶囊底色。
    nonisolated static func topbarTabHoverFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.13 : 0.065)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.10 : 0.048)
    }

    /// 相邻两个非激活顶栏标签间的极淡短竖线颜色。
    nonisolated static func topbarTabSeparator(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.30 : 0.13)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.26 : 0.12)
    }

    /// AppKit 文件树（`FileTree`）Apple 邮件同款中性半透浅灰选中胶囊（绝不使用高饱和亮蓝块抢夺正文焦点）。
    nonisolated static func nsRowSelectionFill(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return NSColor.white.withAlphaComponent(increasedContrast ? 0.22 : 0.125)
        }
        return NSColor(srgbRed: 0.059, green: 0.090, blue: 0.165, alpha: increasedContrast ? 0.17 : 0.085)
    }

    /// AppKit 文件树在增强对比度下的清晰选中描边。
    nonisolated static func nsRowSelectionBorder(dark: Bool, increasedContrast: Bool) -> NSColor {
        guard increasedContrast else { return .clear }
        if dark {
            return NSColor.white.withAlphaComponent(0.62)
        }
        return NSColor(srgbRed: 0.059, green: 0.090, blue: 0.165, alpha: 0.60)
    }

    /// AppKit 文件树悬停态柔和底色。
    nonisolated static func nsRowHoverFill(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return NSColor.white.withAlphaComponent(increasedContrast ? 0.12 : 0.065)
        }
        return NSColor(srgbRed: 0.059, green: 0.090, blue: 0.165, alpha: increasedContrast ? 0.10 : 0.05)
    }

    // MARK: - M30 Agent 面板全细线无卡片令牌（对齐 Apple 邮件编辑区语言）

    /// Agent 已发送用户消息上下双细线与底部贴底输入区顶部分隔细线（左右各内缩 12 pt 同宽对齐）。
    nonisolated static func agentHairline(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.32 : 0.10)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.30 : 0.10)
    }

    /// 状态胶囊填充。
    nonisolated static func agentCompoundPillFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.16 : 0.085)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.12 : 0.055)
    }

    /// 底部无框输入区控件（模型/思考/附件/权限）的克制悬停胶囊底色。
    nonisolated static func agentControlHoverFill(dark: Bool, increasedContrast: Bool) -> Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.16 : 0.09)
        }
        return Color(red: 0.059, green: 0.090, blue: 0.165).opacity(increasedContrast ? 0.12 : 0.06)
    }

    // MARK: - 顶栏失焦统一变暗令牌（与原生 NSToolbar 按钮光学对齐）

    /// 自定义工具胶囊图标、窄态 `▾` 在窗口失焦时的不透明度系数（与相邻原生按钮失焦亮度一致）。
    nonisolated static func toolbarIconOpacity(windowActive: Bool, dark: Bool, increasedContrast: Bool) -> Double {
        guard !windowActive else { return 1.0 }
        if increasedContrast { return dark ? 0.56 : 0.52 }
        return dark ? 0.36 : 0.32
    }

    /// 自定义顶栏文字（笔记标签、关闭 `×`、单文件窗标题）在窗口失焦时的不透明度系数。
    nonisolated static func toolbarTextOpacity(windowActive: Bool, dark: Bool, increasedContrast: Bool) -> Double {
        guard !windowActive else { return 1.0 }
        if increasedContrast { return dark ? 0.62 : 0.58 }
        return dark ? 0.44 : 0.40
    }

    /// 顶栏激活态强调色按钮（`source-mode`、`standalone-toggle-outline`）在失焦时的柔和变暗系数。
    nonisolated static func toolbarActiveAccentOpacity(windowActive: Bool, increasedContrast: Bool) -> Double {
        guard !windowActive else { return 1.0 }
        return increasedContrast ? 0.55 : 0.38
    }

    /// 顶栏自定义分组竖线与非激活标签分隔线在失焦时的变暗系数。
    nonisolated static func toolbarDividerOpacity(windowActive: Bool, increasedContrast: Bool) -> Double {
        guard !windowActive else { return 1.0 }
        return increasedContrast ? 0.55 : 0.38
    }

    /// 顶栏自定义胶囊内选中底托（工具切换选中胶囊、多标签激活内胶囊）在失焦时的柔和弱化系数。
    nonisolated static func toolbarSelectedPillOpacity(windowActive: Bool, increasedContrast: Bool) -> Double {
        guard !windowActive else { return 1.0 }
        return increasedContrast ? 0.72 : 0.52
    }

    /// 顶栏笔记标签 AppKit 按钮文字色：活跃态沿用 `.labelColor` / `.secondaryLabelColor`，失焦态按统一口径变暗。
    nonisolated static func nsTabTitleColor(
        selected: Bool,
        hovered: Bool,
        windowActive: Bool,
        dark: Bool,
        increasedContrast: Bool
    ) -> NSColor {
        let base: NSColor = (selected || hovered) ? .labelColor : .secondaryLabelColor
        guard !windowActive else { return base }
        let factor = toolbarTextOpacity(windowActive: false, dark: dark, increasedContrast: increasedContrast)
        let appearanceName: NSAppearance.Name
        if dark {
            appearanceName = increasedContrast ? .accessibilityHighContrastDarkAqua : .darkAqua
        } else {
            appearanceName = increasedContrast ? .accessibilityHighContrastAqua : .aqua
        }
        var resolved = base.withAlphaComponent(factor)
        if let appearance = NSAppearance(named: appearanceName) {
            appearance.performAsCurrentDrawingAppearance {
                if let rgb = base.usingColorSpace(.sRGB) {
                    resolved = rgb.withAlphaComponent(rgb.alphaComponent * factor)
                }
            }
        }
        return resolved
    }

    /// 动态解析的顶栏笔记标签文字色，随浅/深/增强对比度外观自动响应。
    nonisolated static func dynamicTabTitleColor(
        selected: Bool,
        hovered: Bool,
        windowActive: Bool,
        increasedContrastOverride: Bool = false
    ) -> NSColor {
        guard !windowActive else {
            return (selected || hovered) ? .labelColor : .secondaryLabelColor
        }
        return NSColor(name: nil) { appearance in
            let dark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            let hc = increasedContrastOverride
                || appearance.name == .accessibilityHighContrastAqua
                || appearance.name == .accessibilityHighContrastDarkAqua
            return nsTabTitleColor(
                selected: selected,
                hovered: hovered,
                windowActive: false,
                dark: dark,
                increasedContrast: hc
            )
        }
    }

    /// AppKit 顶栏激活态强调按钮着色：未激活时交回系统原生模板着色；激活态在失焦时柔和变暗，避免刺眼发亮。
    nonisolated static func nsToolbarActiveAccentTint(
        active: Bool,
        windowActive: Bool,
        increasedContrast: Bool
    ) -> NSColor? {
        guard active else { return nil }
        guard !windowActive else { return .controlAccentColor }
        let alpha = toolbarActiveAccentOpacity(windowActive: false, increasedContrast: increasedContrast)
        return NSColor(name: nil) { appearance in
            var tinted = NSColor.controlAccentColor.withAlphaComponent(alpha)
            appearance.performAsCurrentDrawingAppearance {
                if let rgb = NSColor.controlAccentColor.usingColorSpace(.sRGB) {
                    tinted = rgb.withAlphaComponent(rgb.alphaComponent * alpha)
                }
            }
            return tinted
        }
    }
}

// MARK: - 顶栏窗口活跃态统一观测

extension EnvironmentValues {
    @Entry var toolbarWindowActive = true
    @Entry var toolbarWindowActiveOverride: Bool? = nil
    @Entry var toolbarWindowActivityState: ToolbarWindowActivityState? = nil
}

@Observable @MainActor
final class ToolbarWindowActivityState {
    var isActive: Bool

    init(isActive: Bool = false) {
        self.isActive = isActive
    }
}

/// 联合感知 SwiftUI `@Environment(\.controlActiveState)` 与 AppKit `NSWindow.isKeyWindow` /
/// `didBecomeKeyNotification` / `didResignKeyNotification`，确保工具栏内自定义控件在主窗失焦、
/// 挂载于 `NSToolbarItem.view` 的 `NSHostingView` 以及后台截屏失焦态下均可靠同步变暗。
struct ToolbarWindowActivityObserverModifier: ViewModifier {
    @Environment(\.controlActiveState) private var controlActiveState
    @Environment(\.toolbarWindowActiveOverride) private var overrideActive
    @Environment(\.toolbarWindowActivityState) private var externalState

    private var effectiveActive: Bool {
        if let overrideActive { return overrideActive }
        guard let externalState else { return controlActiveState != .inactive }
        return externalState.isActive && (controlActiveState != .inactive || !(NSApp?.isActive ?? true))
    }

    func body(content: Content) -> some View {
        content.environment(\.toolbarWindowActive, effectiveActive)
    }
}

// MARK: - 搜索命中高可读高亮主题（浅 / 深 / 增强对比度三态 WCAG 2.1 验证）

struct SearchHighlightPalette: Equatable, Sendable {
    let background: NSColor
    let foreground: NSColor
}

enum SearchHighlightTheme {
    /// 侧栏面板在浅色与深色下的代表性有效底色（用于静态 WCAG 2.1 对比度测算）。
    nonisolated static let lightPanelSurface = ColorMath.oklch(l: 0.962, c: 0.002, h: 255)
    nonisolated static let darkPanelSurface = ColorMath.oklch(l: 0.215, c: 0.004, h: 260)

    /// 复刻 M19a 暖琥珀调性的三态搜索命中高亮色板：
    /// - 标准浅/深态确保前景色与高亮合成底色对比度 >= 4.5:1（实测 > 6.5:1）；
    /// - 增强对比度浅/深态确保对比度 >= 7.0:1（实测 > 7.5:1）。
    nonisolated static func palette(dark: Bool, increasedContrast: Bool) -> SearchHighlightPalette {
        if dark {
            if increasedContrast {
                return SearchHighlightPalette(
                    background: ColorMath.oklch(l: 0.40, c: 0.092, h: 72, alpha: 0.90),
                    foreground: ColorMath.oklch(l: 0.985, c: 0.022, h: 86)
                )
            }
            return SearchHighlightPalette(
                background: ColorMath.oklch(l: 0.45, c: 0.095, h: 74, alpha: 0.62),
                foreground: ColorMath.oklch(l: 0.955, c: 0.055, h: 84)
            )
        } else {
            if increasedContrast {
                return SearchHighlightPalette(
                    background: NSColor(srgbRed: 0.99, green: 0.83, blue: 0.30, alpha: 0.86),
                    foreground: ColorMath.oklch(l: 0.16, c: 0.036, h: 60)
                )
            }
            return SearchHighlightPalette(
                background: NSColor(srgbRed: 0.99, green: 0.86, blue: 0.42, alpha: 0.60),
                foreground: ColorMath.oklch(l: 0.24, c: 0.058, h: 60)
            )
        }
    }

    nonisolated static let dynamicBackground: NSColor = ColorMath.dynamicColor { dark, hc in
        palette(dark: dark, increasedContrast: hc).background
    }

    nonisolated static let dynamicForeground: NSColor = ColorMath.dynamicColor { dark, hc in
        palette(dark: dark, increasedContrast: hc).foreground
    }

    /// Quick Open 标题/路径命中字符的高可读强调前景色。
    nonisolated static func quickOpenMatchColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        let hue = 252.0
        if dark {
            return increasedContrast
                ? ColorMath.oklch(l: 0.87, c: 0.115, h: hue)
                : ColorMath.oklch(l: 0.77, c: 0.125, h: hue)
        }
        return increasedContrast
            ? ColorMath.oklch(l: 0.33, c: 0.155, h: hue)
            : ColorMath.oklch(l: 0.45, c: 0.140, h: hue)
    }

    nonisolated static let dynamicQuickOpenMatchColor: NSColor = ColorMath.dynamicColor { dark, hc in
        quickOpenMatchColor(dark: dark, increasedContrast: hc)
    }

    /// 构造全文搜索摘要高亮富文本；统一平铺空白字符并做严格 UTF-16 越界防护。
    nonisolated static func attributedSnippet(
        for match: SearchTextMatch,
        fontSize: CGFloat = NSFont.preferredFont(forTextStyle: .callout).pointSize,
        dark: Bool? = nil,
        increasedContrast: Bool? = nil
    ) -> NSAttributedString {
        // 换行、制表符换成空格，摘要排成一段；都是一换一，UTF-16 偏移不变。
        let flat = match.snippet
            .replacingOccurrences(of: "\r", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\t", with: " ")
        let baseFont = NSFont.systemFont(ofSize: fontSize, weight: .regular)
        let text = NSMutableAttributedString(
            string: flat,
            attributes: [
                .foregroundColor: NSColor.labelColor,
                .font: baseFont,
            ]
        )
        let start = Int(match.start) - Int(match.snippetStart)
        let length = Int(match.length)
        if start >= 0, length > 0, start <= text.length, length <= text.length - start {
            let range = NSRange(location: start, length: length)
            let bg: NSColor
            let fg: NSColor
            if let dark, let increasedContrast {
                let resolved = palette(dark: dark, increasedContrast: increasedContrast)
                bg = resolved.background
                fg = resolved.foreground
            } else {
                bg = dynamicBackground
                fg = dynamicForeground
            }
            text.addAttributes([
                .backgroundColor: bg,
                .foregroundColor: fg,
                .font: NSFont.systemFont(ofSize: fontSize, weight: .semibold),
            ], range: range)
        }
        return text
    }

    /// 构造 Quick Open 标题或路径命中高亮富文本；多区间严格越界防护并增强命中字重。
    nonisolated static func attributedQuickOpenText(
        _ value: String,
        ranges: [SearchMatchRange],
        fontSize: CGFloat,
        baseWeight: NSFont.Weight,
        dark: Bool? = nil,
        increasedContrast: Bool? = nil
    ) -> NSAttributedString {
        let baseFont = NSFont.systemFont(ofSize: fontSize, weight: baseWeight)
        let matchFont = NSFont.systemFont(ofSize: fontSize, weight: .semibold)
        let text = NSMutableAttributedString(string: value, attributes: [.font: baseFont])
        let matchColor: NSColor
        if let dark, let increasedContrast {
            matchColor = quickOpenMatchColor(dark: dark, increasedContrast: increasedContrast)
        } else {
            matchColor = dynamicQuickOpenMatchColor
        }
        for match in ranges {
            let start = Int(match.start)
            let length = Int(match.length)
            if start >= 0, length > 0, start <= text.length, length <= text.length - start {
                let range = NSRange(location: start, length: length)
                text.addAttributes([
                    .foregroundColor: matchColor,
                    .font: matchFont,
                ], range: range)
            }
        }
        return text
    }
}

// MARK: - Quick Open 自适应紧凑列表高度

enum QuickOpenLayout {
    nonisolated static let panelWidth: CGFloat = 620
    nonisolated static let rowHeight: CGFloat = 46
    nonisolated static let rowSpacing: CGFloat = 2
    nonisolated static let listVerticalPadding: CGFloat = 6
    nonisolated static let maxListHeight: CGFloat = 360

    /// 按结果数量与实测内容高度计算紧凑列表高度：少结果零空洞，多结果平滑滚动并封顶 360 pt。
    nonisolated static func listHeight(resultCount: Int, measuredContentHeight: CGFloat? = nil) -> CGFloat {
        guard resultCount > 0 else { return 0 }
        let estimated = CGFloat(resultCount) * rowHeight
            + CGFloat(max(0, resultCount - 1)) * rowSpacing
            + listVerticalPadding * 2
        if let measured = measuredContentHeight, measured > 0 {
            return min(ceil(measured), maxListHeight)
        }
        return min(estimated, maxListHeight)
    }
}

// MARK: - 共享悬停 / 选中行与柔和输入槽 SwiftUI 组件

/// 统一列表行背景：柔和强调选中胶囊 + 极淡中性悬停底色 + 增强对比度描边。
struct ChromeInteractiveRow<Content: View>: View {
    @Environment(\.colorSchemeContrast) private var contrast
    let selected: Bool
    var cornerRadius: CGFloat = ChromeMetrics.rowRadius
    var onHoverChange: ((Bool) -> Void)?
    @ViewBuilder let content: (Bool) -> Content
    @State private var hovered = false

    init(
        selected: Bool = false,
        cornerRadius: CGFloat = ChromeMetrics.rowRadius,
        onHoverChange: ((Bool) -> Void)? = nil,
        @ViewBuilder content: @escaping (Bool) -> Content
    ) {
        self.selected = selected
        self.cornerRadius = cornerRadius
        self.onHoverChange = onHoverChange
        self.content = content
    }

    var body: some View {
        let increased = contrast == .increased
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        content(hovered)
            .background(
                ChromePalette.rowBackground(selected: selected, hovered: hovered, increasedContrast: increased),
                in: shape
            )
            .overlay {
                if selected && increased {
                    shape.strokeBorder(
                        ChromePalette.rowSelectionBorder(increasedContrast: true),
                        lineWidth: ChromeMetrics.hairlineBorderWidth(increasedContrast: true)
                    )
                }
            }
            .contentShape(shape)
            .onHover { isHovered in
                hovered = isHovered
                onHoverChange?(isHovered)
            }
    }
}

/// 侧栏面板顶部轻量图标按钮（新建笔记、新建文件夹、刷新等），提供统一圆角悬停反馈。
struct ChromeIconButton: View {
    @Environment(\.colorSchemeContrast) private var contrast
    let systemImage: String
    let help: String
    var size: CGFloat = ChromeMetrics.panelButtonSize
    var iconSize: CGFloat = ChromeMetrics.panelSymbolSize
    var disabled: Bool = false
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        let increased = contrast == .increased
        let shape = RoundedRectangle(cornerRadius: ChromeMetrics.controlRadius, style: .continuous)
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.system(size: iconSize, weight: .regular))
                .foregroundStyle(hovered && !disabled ? .primary : .secondary)
                .frame(width: size, height: size)
                .background(
                    hovered && !disabled
                        ? ChromePalette.controlHoverFill(increasedContrast: increased)
                        : .clear,
                    in: shape
                )
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .onHover { hovered = $0 }
        .help(help)
        .accessibilityLabel(help)
    }
}

/// 侧栏面板统一柔和圆角输入槽（替代原生粗蓝焦点框）。
struct ChromeInputSlot<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    let focused: Bool
    @ViewBuilder let content: () -> Content

    var body: some View {
        let dark = colorScheme == .dark
        let increased = contrast == .increased
        let shape = RoundedRectangle(cornerRadius: ChromeMetrics.controlRadius, style: .continuous)
        content()
            .padding(.horizontal, 9)
            .padding(.vertical, 6)
            .background(
                ChromePalette.inputFieldFill(dark: dark, increasedContrast: increased),
                in: shape
            )
            .overlay {
                shape.strokeBorder(
                    ChromePalette.inputFieldBorder(focused: focused, increasedContrast: increased),
                    lineWidth: focused ? 1.0 : ChromeMetrics.hairlineBorderWidth(increasedContrast: increased)
                )
            }
    }
}
