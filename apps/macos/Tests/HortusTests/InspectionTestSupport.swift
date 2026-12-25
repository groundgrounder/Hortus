import AppKit
import CoreText
@testable import Hortus
@testable import SwiftTerm

#if !HORTUS_DEBUG_INSPECTION
/// 仅服务 `HortusTests` 的公式溢出与终端字形单元格测量辅助（默认构建已从 `Hortus` 生产目标排除 `Inspection/`）。
@MainActor
enum MathInspection {
    static func pageHasHorizontalOverflow(_ view: NSView) -> Bool {
        view.bounds.width > (view.enclosingScrollView?.contentView.bounds.width ?? view.bounds.width) + 0.5
    }
}

@MainActor
enum TerminalFontInspection {
    private static func rect(_ value: CGRect) -> [CGFloat] {
        [value.minX, value.minY, value.width, value.height]
    }

    static func cells(in view: HortusTerminalView) -> [[String: Any]] {
        view.withTerminal { terminal in
            var result: [[String: Any]] = []
            for row in 0..<terminal.rows {
                guard let line = terminal.getLine(row: row) else { continue }
                let info = view.buildAttributedStringLocked(row: row, line: line, cols: terminal.cols)
                for powerline in info.powerlineGlyphs {
                    result.append(["row": row, "column": powerline.column, "width": powerline.columnWidth,
                                   "codepoint": String(format: "%X", powerline.codePoint),
                                   "renderer": "PowerlineRenderer"])
                }
                for segment in info.segments {
                    let text = segment.attributedString
                    let ctLine = CTLineCreateWithAttributedString(text)
                    for run in CTLineGetGlyphRuns(ctLine) as! [CTRun] {
                        let attributes = CTRunGetAttributes(run) as! [NSAttributedString.Key: Any]
                        guard let font = attributes[.font] else { continue }
                        let runFont = font as! CTFont
                        let count = CTRunGetGlyphCount(run)
                        var glyphs = [CGGlyph](repeating: 0, count: count)
                        var indices = [CFIndex](repeating: 0, count: count)
                        CTRunGetGlyphs(run, CFRange(), &glyphs)
                        CTRunGetStringIndices(run, CFRange(), &indices)
                        let policy = attributes[SwiftTermGlyphPolicyKey] as? TerminalGlyphPlacementPolicy
                        for index in 0..<count {
                            let source = (text.string as NSString).rangeOfComposedCharacterSequence(at: indices[index])
                            let character = (text.string as NSString).substring(with: source)
                            guard !character.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
                            let column = segment.column + segment.cellOrdinal(forUTF16: indices[index]) * segment.columnWidth
                            let fit: GlyphSlotFit
                            if let policy {
                                fit = view.glyphSlotFit(font: runFont, glyph: glyphs[index],
                                                       columnWidth: segment.columnWidth, policy: policy)
                            } else if segment.columnWidth >= 2 {
                                fit = view.glyphSlotFit(font: runFont, glyph: glyphs[index], columnWidth: segment.columnWidth)
                            } else if !view.isPrimaryFont(runFont) {
                                fit = view.fallbackGlyphFit(font: runFont, glyph: glyphs[index])
                            } else { fit = .identity }
                            var glyph = glyphs[index]
                            let ink = CTFontGetBoundingRectsForGlyphs(runFont, .horizontal, &glyph, nil, 1)
                            let fitted = CGRect(x: ink.minX * fit.scaleX + fit.dx,
                                                y: ink.minY * fit.scaleY + fit.dy + view.baselineOffset,
                                                width: ink.width * fit.scaleX, height: ink.height * fit.scaleY)
                            let cell = line[column]
                            result.append([
                                "row": row, "column": column, "width": segment.columnWidth,
                                "text": character, "codepoint": character.unicodeScalars.map { String(format: "%X", $0.value) }.joined(separator: "+"),
                                "font": CTFontCopyPostScriptName(runFont) as String, "glyph": Int(glyph),
                                "bold": cell.attribute.style.contains(.bold), "italic": cell.attribute.style.contains(.italic),
                                "provider": policy != nil, "ink": rect(ink), "fitted_ink": rect(fitted),
                                "scale": fit.scaleX, "renderer": "CoreText",
                            ])
                        }
                    }
                }
            }
            return result
        }
    }
}
#endif
