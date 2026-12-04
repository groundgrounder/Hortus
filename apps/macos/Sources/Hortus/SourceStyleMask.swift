import AppKit

/// 零成本 Markdown 语义样式位掩码（与 Rust `hortus-document/src/markdown.rs::Kind::mask` 保持逐位一致）。
struct SourceStyleMask: OptionSet, Hashable, Sendable {
    let rawValue: UInt32
    nonisolated init(rawValue: UInt32) { self.rawValue = rawValue }

    static let marker       = Self(rawValue: 1 << 0)  // 1
    static let strong       = Self(rawValue: 1 << 1)  // 2
    static let emphasis     = Self(rawValue: 1 << 2)  // 4
    static let strike       = Self(rawValue: 1 << 3)  // 8
    static let inlineCode   = Self(rawValue: 1 << 4)  // 16
    static let codeBlock    = Self(rawValue: 1 << 5)  // 32
    static let quote        = Self(rawValue: 1 << 6)  // 64
    static let link         = Self(rawValue: 1 << 7)  // 128
    static let image        = Self(rawValue: 1 << 8)  // 256
    static let tag          = Self(rawValue: 1 << 9)  // 512
    static let highlight    = Self(rawValue: 1 << 10) // 1024
    static let comment      = Self(rawValue: 1 << 11) // 2048
    static let callout      = Self(rawValue: 1 << 12) // 4096
    static let footnote     = Self(rawValue: 1 << 13) // 8192
    static let frontmatter  = Self(rawValue: 1 << 14) // 16384
    static let rule         = Self(rawValue: 1 << 15) // 32768
    static let fencedCode   = Self(rawValue: 1 << 16) // 65536
    static let wiki         = Self(rawValue: 1 << 18)
    static let unresolved   = Self(rawValue: 1 << 19)
    static let calloutTitle = Self(rawValue: 1 << 20)

    static let code: Self = [.inlineCode, .codeBlock]
    static let wikiLink: Self = [.link, .wiki]
    static let quoteOrCallout: Self = [.quote, .callout]
    static let codeOrFenced: Self = [.codeBlock, .fencedCode]
    static let blockCodeOrMeta: Self = [.codeBlock, .fencedCode, .frontmatter, .rule]

    /// 高 8 位承载 ATX/Setext 标题级别（1...6，非标题为 0）。
    nonisolated var headingLevel: Int { Int(rawValue >> 24) }
    nonisolated var hasHeading: Bool { headingLevel > 0 }

    nonisolated func containsAny(_ other: Self) -> Bool {
        !intersection(other).isEmpty
    }
}

/// 跨多文件复用的 macOS 排版与文本小工具，收口重复实现避免行为漂移。
enum MacTextUtilities {
    /// 判断源码行是否为仅含 `>` 与空白的空引用行。
    nonisolated static func isEmptyQuoteLine(_ rawLine: String) -> Bool {
        rawLine.contains(">") && rawLine.allSatisfy { $0 == ">" || $0.isWhitespace }
    }

    /// 将 UTF-8 字节偏移转换为对应字符串内的 UTF-16 单元偏移。
    nonisolated static func utf16Offset(byte: Int, in text: String) -> Int? {
        guard byte >= 0, byte <= text.utf8.count else { return nil }
        let utf8 = text.utf8
        guard let end = utf8.index(utf8.startIndex, offsetBy: byte, limitedBy: utf8.endIndex) else { return nil }
        return String(decoding: utf8[utf8.startIndex..<end], as: UTF8.self).utf16.count
    }

    /// 统一判断视图当前是否处于高对比度外观（含系统辅助功能设置与外观匹配）。
    @MainActor
    static func increasedContrast(for view: NSView, override: Bool = false) -> Bool {
        let best = view.effectiveAppearance.bestMatch(from: [
            .accessibilityHighContrastAqua, .accessibilityHighContrastDarkAqua, .aqua, .darkAqua
        ])
        return override
            || NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
            || best == .accessibilityHighContrastAqua
            || best == .accessibilityHighContrastDarkAqua
    }

    /// 将 Callout 类型名格式化为首字母大写、其余小写的展示标题（如 `NOTE` -> `Note`）。
    nonisolated static func formatCalloutTitle(_ rawKind: String) -> String {
        let trimmed = rawKind.trimmingCharacters(in: .whitespaces)
        guard let first = trimmed.first else { return "" }
        return String(first).uppercased() + trimmed.dropFirst().lowercased()
    }
}
