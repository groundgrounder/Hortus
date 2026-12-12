import CoreGraphics
import CoreText
import Foundation
import HortusCore

#if canImport(AppKit)
import AppKit

public typealias HortusFont = NSFont
public typealias HortusColor = NSColor

public enum PlatformGraphics {
    public static var textColor: HortusColor { .textColor }
    public static var labelColor: HortusColor { .labelColor }
    public static var secondaryLabelColor: HortusColor { .secondaryLabelColor }
    public static var tertiaryLabelColor: HortusColor { .tertiaryLabelColor }
    public static var quaternaryLabelColor: HortusColor { .quaternaryLabelColor }
    public static var linkColor: HortusColor { .linkColor }
    public static var accentColor: HortusColor { .controlAccentColor }
    public static var systemYellow: HortusColor { .systemYellow }

    public static func systemFont(ofSize size: Double, weight: HortusFont.Weight = .regular) -> HortusFont {
        NSFont.systemFont(ofSize: size, weight: weight)
    }

    public static func monospacedFont(ofSize size: Double, weight: HortusFont.Weight = .regular) -> HortusFont {
        NSFont.monospacedSystemFont(ofSize: size, weight: weight)
    }

    public static func namedFont(_ name: String, size: Double) -> HortusFont? {
        NSFont(name: name, size: size)
    }

    public static func italicFont(_ font: HortusFont) -> HortusFont {
        NSFontManager.shared.convert(font, toHaveTrait: .italicFontMask)
    }

    public static func hasItalicTrait(_ font: HortusFont) -> Bool {
        font.fontDescriptor.symbolicTraits.contains(.italic)
    }

    public static func fontAscender(_ font: HortusFont) -> Double {
        Double(font.ascender)
    }

    public static func sRGBCGColor(_ color: HortusColor) -> CGColor {
        color.usingColorSpace(.sRGB)?.cgColor ?? color.cgColor
    }

    @MainActor
    public static func legacyScrollbarThickness() -> Double {
        NSScroller.preferredScrollerStyle == .legacy
            ? NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) : 0
    }

    public static func measurePrefixWidth(in text: NSString, range: NSRange, size: Double) -> Double {
        guard range.location <= text.length, range.length <= text.length - range.location else { return 0 }
        let paragraph = text.paragraphRange(for: range)
        let prefix = text.substring(with: NSRange(location: paragraph.location, length: range.location - paragraph.location))
        return Double((prefix as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: size)]).width)
    }

    public static func svgImageSize(url: URL) -> CGSize? {
        guard let image = NSImage(contentsOf: url), image.size.width > 0, image.size.height > 0 else { return nil }
        return image.size
    }

    public static func svgCGImage(url: URL) -> CGImage? {
        guard let native = NSImage(contentsOf: url) else { return nil }
        var rect = CGRect(origin: .zero, size: native.size)
        return native.cgImage(forProposedRect: &rect, context: nil, hints: nil)
    }

    public static func makeDiagramEngine() throws -> DiagramEngine {
        try DiagramEngine()
    }
}
#endif
