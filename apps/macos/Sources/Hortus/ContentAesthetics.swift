import AppKit

/// M19a 正文画布排版与组件美学共享令牌：
/// - 统一 OKLCH → sRGB 颜色构造与 WCAG 2.1 对比度工具（与 Mermaid `theme.rs` 低饱和调性同源）；
/// - Callout 6 组语义分色与 SF Symbols 矢量图标映射；
/// - 行内代码 / 正文标签 / 荧光高亮圆角微胶囊属性与色板；
/// - 矢量圆角任务复选框与已完成态色板；
/// - Frontmatter 结构化摘要解析器。

extension NSAttributedString.Key {
    /// 行内圆角微胶囊展示掩码（`InlinePillMask.rawValue`），仅用于 TextKit 2 展示绘制，不写入原始存储。
    static let inlinePill = NSAttributedString.Key("HortusInlinePill")
    /// 矢量圆角任务复选框标记（`Bool`：`true` 已完成，`false` 未完成），仅用于展示绘制。
    static let vectorTaskCheckbox = NSAttributedString.Key("HortusVectorTaskCheckbox")
    /// Callout 语义标题行标识（`CalloutKind.rawValue`），用于在绘制层对齐图标与语义色彩。
    static let calloutTitleKind = NSAttributedString.Key("HortusCalloutTitleKind")
}

// MARK: - OKLCH 与 WCAG 2.1 色彩工具

enum ColorMath {
    /// 构造跟随当前 `NSAppearance`（浅色 / 深色 / 增强对比度）自动解析的动态 `NSColor`。
    nonisolated static func dynamicColor(
        _ provider: @escaping @Sendable (_ dark: Bool, _ increasedContrast: Bool) -> NSColor
    ) -> NSColor {
        NSColor(name: nil) { appearance in
            let best = appearance.bestMatch(from: [
                .accessibilityHighContrastDarkAqua,
                .accessibilityHighContrastAqua,
                .darkAqua,
                .aqua,
            ])
            let dark = (best == .darkAqua || best == .accessibilityHighContrastDarkAqua)
            let hc = (best == .accessibilityHighContrastAqua || best == .accessibilityHighContrastDarkAqua)
                || NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
            return provider(dark, hc)
        }
    }

    /// 近似浅色与深色系统正文画布基准底色（用于静态合成与 WCAG 2.1 对比度测算）。
    nonisolated static let lightCanvasBackground = NSColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
    nonisolated static let darkCanvasBackground = NSColor(srgbRed: 0.118, green: 0.118, blue: 0.122, alpha: 1.0)

    /// 从 OKLCH（感知明度 `l ∈ [0, 1]`、彩度 `c >= 0`、色相角 `h°`）构造 sRGB `NSColor`。
    /// 采用 Björn Ottosson OKLab 线性变换矩阵，与 `crates/hortus-diagram` 保持色相一致。
    nonisolated static func oklch(l: Double, c: Double, h: Double, alpha: Double = 1.0) -> NSColor {
        let rad = h * Double.pi / 180.0
        let a = c * cos(rad)
        let b = c * sin(rad)

        let l_ = l + 0.3963377774 * a + 0.2158037573 * b
        let m_ = l - 0.1055613458 * a - 0.0638541728 * b
        let s_ = l - 0.0894841775 * a - 1.2914855480 * b

        let l3 = l_ * l_ * l_
        let m3 = m_ * m_ * m_
        let s3 = s_ * s_ * s_

        let rLin = +4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3
        let gLin = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3
        let bLin = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3

        func encode(_ linear: Double) -> CGFloat {
            let clamped = min(max(linear, 0.0), 1.0)
            if clamped <= 0.0031308 {
                return CGFloat(12.92 * clamped)
            }
            return CGFloat(1.055 * pow(clamped, 1.0 / 2.4) - 0.055)
        }

        return NSColor(
            srgbRed: encode(rLin),
            green: encode(gLin),
            blue: encode(bLin),
            alpha: CGFloat(min(max(alpha, 0.0), 1.0))
        )
    }

    /// 提取颜色的 sRGB 分量 `(r, g, b, a)`；若为动态系统色则在指定外观下解析。
    nonisolated static func srgbComponents(of color: NSColor, dark: Bool = false) -> (r: Double, g: Double, b: Double, a: Double) {
        if let direct = color.usingColorSpace(.sRGB) {
            return (
                Double(direct.redComponent),
                Double(direct.greenComponent),
                Double(direct.blueComponent),
                Double(direct.alphaComponent)
            )
        }
        var result: (Double, Double, Double, Double) = (0, 0, 0, 1)
        let appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        appearance?.performAsCurrentDrawingAppearance {
            let resolved = color.usingColorSpace(.sRGB) ?? color
            result = (
                Double(resolved.redComponent),
                Double(resolved.greenComponent),
                Double(resolved.blueComponent),
                Double(resolved.alphaComponent)
            )
        }
        return result
    }

    /// 将前景半透明色以标准 Porter-Duff SourceOver 合成至不透明底色。
    nonisolated static func composite(_ foreground: NSColor, over background: NSColor, dark: Bool = false) -> NSColor {
        let fg = srgbComponents(of: foreground, dark: dark)
        let bg = srgbComponents(of: background, dark: dark)
        let alpha = min(max(fg.a, 0.0), 1.0)
        let inv = 1.0 - alpha
        return NSColor(
            srgbRed: CGFloat(fg.r * alpha + bg.r * inv),
            green: CGFloat(fg.g * alpha + bg.g * inv),
            blue: CGFloat(fg.b * alpha + bg.b * inv),
            alpha: 1.0
        )
    }

    /// WCAG 2.1 相对亮度 `L ∈ [0, 1]`。
    nonisolated static func relativeLuminance(of color: NSColor, dark: Bool = false) -> Double {
        let c = srgbComponents(of: color, dark: dark)
        func linearize(_ channel: Double) -> Double {
            if channel <= 0.04045 { return channel / 12.92 }
            return pow((channel + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linearize(c.r) + 0.7152 * linearize(c.g) + 0.0722 * linearize(c.b)
    }

    /// 计算前景色在给定不透明背景上的 WCAG 2.1 对比度（自动对半透明前景做 SourceOver 合成）。
    nonisolated static func contrastRatio(foreground: NSColor, over background: NSColor, dark: Bool = false) -> Double {
        let fgSolid = composite(foreground, over: background, dark: dark)
        let l1 = relativeLuminance(of: fgSolid, dark: dark)
        let l2 = relativeLuminance(of: background, dark: dark)
        let lighter = max(l1, l2)
        let darker = min(l1, l2)
        return (lighter + 0.05) / (darker + 0.05)
    }
}

// MARK: - Callout 语义分色与图标映射

/// Callout 6 组语义类别（与 Mermaid `theme.rs` 低饱和 OKLCH 6 色协调）。
enum CalloutKind: String, CaseIterable, Hashable, Sendable {
    case note
    case tip
    case warning
    case danger
    case example
    case quote

    /// 映射原始 Callout 类型标识（含全部常用别名与未知类型回退至 `.note`）。
    nonisolated static func from(rawType: String) -> CalloutKind {
        let normalized = rawType.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch normalized {
        case "note", "info", "abstract", "summary", "tldr", "todo":
            return .note
        case "tip", "hint", "important", "success", "check", "done":
            return .tip
        case "warning", "caution", "attention", "question", "help", "faq":
            return .warning
        case "danger", "failure", "fail", "missing", "bug", "error":
            return .danger
        case "example":
            return .example
        case "quote", "cite":
            return .quote
        default:
            return .note
        }
    }

    /// 从原始 Markdown Callout 标题行提取 `[!<type>]` 内的类型词（支持嵌套 `>` 与可折叠 `+/-` 后缀）。
    nonisolated static func extractRawType(from line: String) -> String? {
        var slice = line[...]
        while true {
            slice = slice.drop { $0 == " " || $0 == "\t" || $0 == "\u{2060}" }
            if slice.first == ">" {
                slice = slice.dropFirst()
            } else {
                break
            }
        }
        guard slice.hasPrefix("[!") else { return nil }
        let afterOpen = slice.dropFirst(2)
        guard let closeIndex = afterOpen.firstIndex(of: "]") else { return nil }
        let raw = String(afterOpen[..<closeIndex]).trimmingCharacters(in: .whitespacesAndNewlines)
        return raw.isEmpty ? nil : raw
    }

    /// 对应轻量 SF Symbols 矢量图标名。
    nonisolated var symbolName: String {
        switch self {
        case .note: return "info.circle"
        case .tip: return "lightbulb"
        case .warning: return "exclamationmark.triangle"
        case .danger: return "xmark.octagon"
        case .example: return "list.bullet.rectangle"
        case .quote: return "quote.opening"
        }
    }

    /// 对应 Mermaid `theme.rs` 低饱和 OKLCH 色相角；`.quote` 使用沉静中性灰。
    nonisolated var hue: Double? {
        switch self {
        case .note: return 252.0
        case .tip: return 182.0
        case .warning: return 66.0
        case .danger: return 12.0
        case .example: return 286.0
        case .quote: return nil
        }
    }
}

/// 单个 Callout 块在当前文档坐标系中的覆盖范围与语义类型（阅读态与编辑态统一使用）。
struct CalloutBlockDescriptor: Equatable, Hashable, Sendable {
    var range: NSRange
    var titleLine: NSRange
    var kind: CalloutKind
}

/// Callout 语义色板（浅色 / 深色 / 增强对比度三态独立调校）。
struct CalloutPalette: Equatable, Sendable {
    let background: NSColor
    let border: NSColor
    let accentBar: NSColor
    let title: NSColor
}

enum CalloutTheme {
    static let cornerRadius: CGFloat = 10.0
    static let borderWidth: CGFloat = 0.5
    static let increasedContrastBorderWidth: CGFloat = 0.9
    static let accentBarWidth: CGFloat = 3.0
    static let iconHorizontalGap: CGFloat = 6.0

    nonisolated static func iconSize(fontSize: Double) -> CGFloat {
        min(18, max(12, (13.5 * fontSize / 15.0).rounded()))
    }

    /// 标题行因绘制左侧矢量图标而额外预留的水平空间（图标宽度 + 清晰水平间距）。
    nonisolated static func titleIconReservedWidth(fontSize: Double) -> CGFloat {
        iconSize(fontSize: fontSize) + iconHorizontalGap
    }

    nonisolated static func cardVerticalPadding(fontSize: Double) -> CGFloat {
        max(7, (9.0 * fontSize / 15.0).rounded())
    }

    private nonisolated static let dynamicTitles: [CalloutKind: NSColor] = Dictionary(
        uniqueKeysWithValues: CalloutKind.allCases.map { kind in
            (kind, ColorMath.dynamicColor { dark, hc in
                palette(for: kind, dark: dark, increasedContrast: hc).title
            })
        }
    )

    /// 自适应浅/深/增强对比度的动态 Callout 标题前景色，切换系统外观即刻刷新零滞后。
    nonisolated static func dynamicTitleColor(for kind: CalloutKind) -> NSColor {
        dynamicTitles[kind] ?? palette(for: kind, dark: false, increasedContrast: false).title
    }

    nonisolated static func palette(for kind: CalloutKind, dark: Bool, increasedContrast: Bool) -> CalloutPalette {
        if let hue = kind.hue {
            let isAmber = kind == .warning
            if dark {
                if increasedContrast {
                    return CalloutPalette(
                        background: ColorMath.oklch(l: 0.215, c: 0.030, h: hue, alpha: 0.94),
                        border: ColorMath.oklch(l: 0.62, c: 0.095, h: hue, alpha: 0.90),
                        accentBar: ColorMath.oklch(l: 0.77, c: 0.130, h: hue),
                        title: ColorMath.oklch(l: isAmber ? 0.88 : 0.86, c: isAmber ? 0.105 : 0.110, h: hue)
                    )
                }
                return CalloutPalette(
                    background: ColorMath.oklch(l: 0.240, c: 0.022, h: hue, alpha: 0.88),
                    border: ColorMath.oklch(l: 0.42, c: 0.055, h: hue, alpha: 0.62),
                    accentBar: ColorMath.oklch(l: 0.68, c: 0.110, h: hue),
                    title: ColorMath.oklch(l: isAmber ? 0.82 : 0.79, c: isAmber ? 0.105 : 0.112, h: hue)
                )
            } else {
                if increasedContrast {
                    return CalloutPalette(
                        background: ColorMath.oklch(l: 0.954, c: 0.026, h: hue, alpha: 0.96),
                        border: ColorMath.oklch(l: 0.56, c: 0.095, h: hue, alpha: 0.85),
                        accentBar: ColorMath.oklch(l: 0.44, c: 0.135, h: hue),
                        title: ColorMath.oklch(l: isAmber ? 0.33 : 0.33, c: isAmber ? 0.105 : 0.125, h: hue)
                    )
                }
                return CalloutPalette(
                    background: ColorMath.oklch(l: 0.968, c: 0.018, h: hue, alpha: 0.94),
                    border: ColorMath.oklch(l: 0.845, c: 0.045, h: hue, alpha: 0.78),
                    accentBar: ColorMath.oklch(l: 0.57, c: 0.115, h: hue),
                    title: ColorMath.oklch(l: isAmber ? 0.41 : 0.42, c: isAmber ? 0.112 : 0.122, h: hue)
                )
            }
        } else {
            // `.quote` / `cite`：沉静中性灰
            let neutralHue = dark ? 260.0 : 255.0
            if dark {
                if increasedContrast {
                    return CalloutPalette(
                        background: ColorMath.oklch(l: 0.215, c: 0.008, h: neutralHue, alpha: 0.94),
                        border: ColorMath.oklch(l: 0.60, c: 0.014, h: neutralHue, alpha: 0.88),
                        accentBar: ColorMath.oklch(l: 0.74, c: 0.016, h: neutralHue),
                        title: ColorMath.oklch(l: 0.89, c: 0.010, h: neutralHue)
                    )
                }
                return CalloutPalette(
                    background: ColorMath.oklch(l: 0.240, c: 0.006, h: neutralHue, alpha: 0.88),
                    border: ColorMath.oklch(l: 0.40, c: 0.010, h: neutralHue, alpha: 0.62),
                    accentBar: ColorMath.oklch(l: 0.60, c: 0.014, h: neutralHue),
                    title: ColorMath.oklch(l: 0.80, c: 0.012, h: neutralHue)
                )
            } else {
                if increasedContrast {
                    return CalloutPalette(
                        background: ColorMath.oklch(l: 0.950, c: 0.007, h: neutralHue, alpha: 0.96),
                        border: ColorMath.oklch(l: 0.54, c: 0.014, h: neutralHue, alpha: 0.85),
                        accentBar: ColorMath.oklch(l: 0.42, c: 0.016, h: neutralHue),
                        title: ColorMath.oklch(l: 0.29, c: 0.012, h: neutralHue)
                    )
                }
                return CalloutPalette(
                    background: ColorMath.oklch(l: 0.964, c: 0.005, h: neutralHue, alpha: 0.94),
                    border: ColorMath.oklch(l: 0.840, c: 0.010, h: neutralHue, alpha: 0.78),
                    accentBar: ColorMath.oklch(l: 0.56, c: 0.014, h: neutralHue),
                    title: ColorMath.oklch(l: 0.38, c: 0.014, h: neutralHue)
                )
            }
        }
    }
}

// MARK: - 行内微胶囊（行内代码 / 正文标签 / 荧光高亮）

struct InlinePillMask: OptionSet, Hashable, Sendable {
    let rawValue: Int
    nonisolated init(rawValue: Int) { self.rawValue = rawValue }

    static let inlineCode = Self(rawValue: 1 << 0)
    static let tag        = Self(rawValue: 1 << 1)
    static let highlight  = Self(rawValue: 1 << 2)
}

struct InlinePillStyle: Equatable, Sendable {
    let fill: NSColor
    let border: NSColor?
    let borderWidth: CGFloat
    let cornerRadius: CGFloat
    let horizontalPadding: CGFloat
    let verticalPadding: CGFloat
}

enum InlinePillTheme {
    nonisolated static func inlineCodeStyle(dark: Bool, increasedContrast: Bool) -> InlinePillStyle {
        let fill: NSColor
        let border: NSColor
        if dark {
            fill = increasedContrast
                ? ColorMath.oklch(l: 0.295, c: 0.012, h: 260, alpha: 0.96)
                : ColorMath.oklch(l: 0.265, c: 0.010, h: 260, alpha: 0.92)
            border = increasedContrast
                ? ColorMath.oklch(l: 0.58, c: 0.016, h: 260, alpha: 0.90)
                : ColorMath.oklch(l: 0.39, c: 0.014, h: 260, alpha: 0.72)
        } else {
            fill = increasedContrast
                ? ColorMath.oklch(l: 0.928, c: 0.009, h: 255, alpha: 0.96)
                : ColorMath.oklch(l: 0.954, c: 0.006, h: 255, alpha: 0.94)
            border = increasedContrast
                ? ColorMath.oklch(l: 0.58, c: 0.014, h: 255, alpha: 0.85)
                : ColorMath.oklch(l: 0.855, c: 0.010, h: 255, alpha: 0.80)
        }
        return InlinePillStyle(
            fill: fill,
            border: border,
            borderWidth: increasedContrast ? 0.75 : 0.5,
            cornerRadius: 4.5,
            horizontalPadding: 2.75,
            verticalPadding: 1.25
        )
    }

    nonisolated static func tagStyle(dark: Bool, increasedContrast: Bool) -> InlinePillStyle {
        let hue = 252.0
        let fill: NSColor
        let border: NSColor
        if dark {
            fill = increasedContrast
                ? ColorMath.oklch(l: 0.265, c: 0.042, h: hue, alpha: 0.96)
                : ColorMath.oklch(l: 0.280, c: 0.032, h: hue, alpha: 0.86)
            border = increasedContrast
                ? ColorMath.oklch(l: 0.64, c: 0.100, h: hue, alpha: 0.92)
                : ColorMath.oklch(l: 0.44, c: 0.068, h: hue, alpha: 0.68)
        } else {
            fill = increasedContrast
                ? ColorMath.oklch(l: 0.935, c: 0.032, h: hue, alpha: 0.96)
                : ColorMath.oklch(l: 0.952, c: 0.022, h: hue, alpha: 0.94)
            border = increasedContrast
                ? ColorMath.oklch(l: 0.56, c: 0.095, h: hue, alpha: 0.85)
                : ColorMath.oklch(l: 0.845, c: 0.048, h: hue, alpha: 0.78)
        }
        return InlinePillStyle(
            fill: fill,
            border: border,
            borderWidth: increasedContrast ? 0.75 : 0.5,
            cornerRadius: 5.0,
            horizontalPadding: 3.0,
            verticalPadding: 1.25
        )
    }

    /// 自适应浅/深/增强对比度的动态标签前景色。
    nonisolated static let dynamicTagTextColor: NSColor = ColorMath.dynamicColor { dark, hc in
        tagTextColor(dark: dark, increasedContrast: hc)
    }

    nonisolated static func tagTextColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        let hue = 252.0
        if dark {
            return increasedContrast
                ? ColorMath.oklch(l: 0.88, c: 0.095, h: hue)
                : ColorMath.oklch(l: 0.79, c: 0.105, h: hue)
        } else {
            return increasedContrast
                ? ColorMath.oklch(l: 0.32, c: 0.125, h: hue)
                : ColorMath.oklch(l: 0.43, c: 0.115, h: hue)
        }
    }

    nonisolated static func highlightStyle(dark: Bool, increasedContrast: Bool) -> InlinePillStyle {
        let fill: NSColor
        let border: NSColor?
        if dark {
            fill = increasedContrast
                ? NSColor(srgbRed: 0.98, green: 0.78, blue: 0.28, alpha: 0.34)
                : NSColor(srgbRed: 0.96, green: 0.74, blue: 0.24, alpha: 0.26)
            border = increasedContrast
                ? NSColor(srgbRed: 0.98, green: 0.82, blue: 0.38, alpha: 0.55)
                : NSColor(srgbRed: 0.96, green: 0.78, blue: 0.34, alpha: 0.22)
        } else {
            fill = increasedContrast
                ? NSColor(srgbRed: 0.99, green: 0.84, blue: 0.34, alpha: 0.58)
                : NSColor(srgbRed: 0.99, green: 0.87, blue: 0.44, alpha: 0.44)
            border = increasedContrast
                ? NSColor(srgbRed: 0.70, green: 0.50, blue: 0.06, alpha: 0.58)
                : nil
        }
        return InlinePillStyle(
            fill: fill,
            border: border,
            borderWidth: increasedContrast ? 0.75 : 0.5,
            cornerRadius: 4.0,
            horizontalPadding: 2.25,
            verticalPadding: 1.0
        )
    }
}

// MARK: - 矢量圆角任务复选框与已完成态色板

enum TaskCheckboxTheme {
    static let cornerRadius: CGFloat = 3.75

    nonisolated static func boxSize(fontSize: Double) -> CGFloat {
        min(18, max(12, (13.0 * fontSize / 15.0).rounded()))
    }

    nonisolated static func uncheckedFill(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return ColorMath.oklch(l: increasedContrast ? 0.20 : 0.22, c: 0.008, h: 260, alpha: 0.92)
        }
        return ColorMath.oklch(l: 0.995, c: 0.002, h: 255, alpha: 0.95)
    }

    nonisolated static func uncheckedBorder(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return ColorMath.oklch(l: increasedContrast ? 0.78 : 0.56, c: 0.014, h: 260)
        }
        return ColorMath.oklch(l: increasedContrast ? 0.40 : 0.66, c: 0.014, h: 255)
    }

    nonisolated static func checkedFill(dark: Bool, increasedContrast: Bool) -> NSColor {
        let hue = 252.0
        if dark {
            return ColorMath.oklch(l: increasedContrast ? 0.64 : 0.57, c: increasedContrast ? 0.135 : 0.115, h: hue)
        }
        return ColorMath.oklch(l: increasedContrast ? 0.42 : 0.53, c: increasedContrast ? 0.140 : 0.120, h: hue)
    }

    nonisolated static func checkedCheckmark(dark: Bool, increasedContrast: Bool) -> NSColor {
        NSColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
    }

    /// 自适应浅/深/增强对比度的动态已完成任务正文前景色。
    nonisolated static let dynamicCompletedTextColor: NSColor = ColorMath.dynamicColor { dark, hc in
        completedTextColor(dark: dark, increasedContrast: hc)
    }

    /// 已完成任务行正文轻度退后前景色（保证浅/深/增强对比度三态均满足 WCAG >= 4.5:1）。
    nonisolated static func completedTextColor(dark: Bool, increasedContrast: Bool) -> NSColor {
        if dark {
            return ColorMath.oklch(l: increasedContrast ? 0.78 : 0.67, c: 0.008, h: 260)
        }
        return ColorMath.oklch(l: increasedContrast ? 0.40 : 0.50, c: 0.008, h: 255)
    }
}

// MARK: - Frontmatter 结构化摘要解析器

struct FrontmatterSummary: Equatable, Sendable {
    enum Field: Equatable, Sendable {
        case scalar(key: String, value: String)
        case pills(key: String, items: [String], isTag: Bool)
        case plain(String)
    }

    let label: String
    let fields: [Field]

    private static let pillKeys: Set<String> = ["tags", "tag", "aliases", "alias"]
    private static let tagKeys: Set<String> = ["tags", "tag"]

    /// 解析折叠 Frontmatter 单行摘要（兼容 `tags: [a, b]`、YAML 块列表 `tags: · - a · - b`、空值与引号）。
    nonisolated static func parse(_ rawLine: String) -> FrontmatterSummary {
        let trimmed = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
        let localizedLabel = L10n.string("Properties")
        var label = localizedLabel
        var rest = trimmed[...]

        for candidate in [localizedLabel, "Properties", "属性"] where !candidate.isEmpty {
            if rest.hasPrefix(candidate) {
                let after = rest.dropFirst(candidate.count)
                if after.isEmpty || after.first?.isWhitespace == true {
                    label = candidate
                    rest = after.drop { $0.isWhitespace }
                    break
                }
            }
        }

        guard !rest.isEmpty else {
            return FrontmatterSummary(label: label, fields: [])
        }

        let tokens = rest.components(separatedBy: "  ·  ")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }

        var fields: [Field] = []
        var index = 0
        while index < tokens.count {
            let token = tokens[index]
            if let colon = token.firstIndex(of: ":") {
                let key = String(token[..<colon]).trimmingCharacters(in: .whitespaces)
                let rawValue = String(token[token.index(after: colon)...]).trimmingCharacters(in: .whitespaces)
                let lowerKey = key.lowercased()

                if rawValue.isEmpty {
                    // 收集后续 YAML 列表项（`- item`）
                    var collected: [String] = []
                    var scan = index + 1
                    while scan < tokens.count {
                        let next = tokens[scan]
                        if next.hasPrefix("- ") || next == "-" {
                            let item = cleanItem(String(next.dropFirst(next.hasPrefix("- ") ? 2 : 1)))
                            if !item.isEmpty { collected.append(item) }
                            scan += 1
                        } else {
                            break
                        }
                    }
                    if scan > index + 1 {
                        if !collected.isEmpty {
                            fields.append(.pills(key: key, items: collected, isTag: tagKeys.contains(lowerKey)))
                        }
                        index = scan
                        continue
                    }
                    // 空值字段安全忽略或留空不崩溃
                    if !key.isEmpty && !pillKeys.contains(lowerKey) {
                        fields.append(.scalar(key: key, value: ""))
                    }
                    index += 1
                    continue
                }

                let isBracketArray = rawValue.hasPrefix("[") && rawValue.hasSuffix("]")
                if isBracketArray || pillKeys.contains(lowerKey) {
                    let inner: String
                    if isBracketArray {
                        inner = String(rawValue.dropFirst().dropLast())
                    } else {
                        inner = rawValue
                    }
                    let items = inner.split(separator: ",")
                        .map { cleanItem(String($0)) }
                        .filter { !$0.isEmpty }
                    if !items.isEmpty {
                        fields.append(.pills(key: key, items: items, isTag: tagKeys.contains(lowerKey)))
                    }
                } else {
                    fields.append(.scalar(key: key, value: cleanItem(rawValue)))
                }
            } else {
                fields.append(.plain(cleanItem(token)))
            }
            index += 1
        }
        return FrontmatterSummary(label: label, fields: fields)
    }

    private nonisolated static func cleanItem(_ raw: String) -> String {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.count >= 2 {
            if (s.hasPrefix("\"") && s.hasSuffix("\"")) || (s.hasPrefix("'") && s.hasSuffix("'")) {
                s = String(s.dropFirst().dropLast()).trimmingCharacters(in: .whitespacesAndNewlines)
            }
        }
        return s
    }
}

/// 内联 Mermaid 图右上角专注模式按钮色板（浅/深/高对比度三态语义令牌）。
enum DiagramFocusButtonTheme {
    struct VisualStyle: Equatable, Sendable {
        let fill: NSColor
        let border: NSColor
        let borderWidth: CGFloat
        let foreground: NSColor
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
}
