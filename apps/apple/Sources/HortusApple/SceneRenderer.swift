import CoreGraphics
import CoreText
import Foundation
import HortusCore

public typealias DiagramText = SceneText

public extension ScenePoint {
    var cgPoint: CGPoint { CGPoint(x: x, y: y) }
}
public extension SceneRect {
    var cgRect: CGRect { CGRect(x: x, y: y, width: width, height: height) }
}
public extension SceneColor {
    var cgColor: CGColor { CGColor(srgbRed: r, green: g, blue: b, alpha: a) }
}
public extension SceneHit {
    var accessibilityLabel: String {
        [prefix, label.replacingOccurrences(of: "<br\\s*/?>", with: "，", options: [.regularExpression, .caseInsensitive])]
            .compactMap { $0 }.joined(separator: "，")
    }
}
public typealias DiagramHit = SceneHit

public enum DiagramSceneFailure: Error {
    case schema(UInt32)
    case sourceRange
    case staleRequest
}

public struct DiagramScene: Sendable {
    public let sceneData: SceneData
    public let identity: DiagramIdentity
    public let graphMetrics: DiagramGraphMetrics?
    public let width, height: Double
    public let primitives: [ScenePrimitive]
    public let hitRegions: [SceneHit]
    public init(_ scene: SceneData) throws {
        guard scene.schemaVersion == 2 else { throw DiagramSceneFailure.schema(scene.schemaVersion) }
        sceneData = scene
        identity = scene.identity; graphMetrics = scene.graphMetrics
        width = scene.width; height = scene.height
        primitives = scene.primitives; hitRegions = scene.hitRegions
    }
}

/// 缓存键不含排版坐标；同一段文字改变位置后继续复用不可变 CTLine。
public struct DiagramLineKey: Hashable {
    public let text, family: String
    public let size: Double
    public let weight: UInt16
    public let color: SceneColor
    public init(_ span: SceneText) {
        text = span.text; family = span.fontFamily; size = span.fontSize; weight = span.fontWeight; color = span.color
    }
}

public struct DiagramDrawing {
    public let bounds: CGRect
    public let paths: [CGPath]
}

/// 光标定位高亮：淡底与细边框都在图元之前绘制，文字始终保持原色。
public extension SceneRenderer {
    struct Highlight {
        public let rect: CGRect
        public let color: CGColor
        public let border: CGColor
        public init(rect: CGRect, color: CGColor, border: CGColor) {
            self.rect = rect
            self.color = color
            self.border = border
        }
    }
}

/// CoreText 对象不可变，可在后台准备，主线程只提交绘制指令。
public final class PreparedScene: @unchecked Sendable {
    public let scene: DiagramScene
    public let lines: [(DiagramText, CTLine)]
    public let drawings: [DiagramDrawing?]
    public let payloadBytes: Int
    public let sourceRanges: [String: NSRange]
    public let edgeRanges: [UInt64: NSRange]
    public let edgeLabels: [UInt64: String]
    public let acceptsInteraction: Bool
    public init(scene: DiagramScene, payloadBytes: Int = 0, sourceRanges: [String: NSRange] = [:], edgeRanges: [UInt64: NSRange] = [:], edgeLabels: [UInt64: String] = [:], lineProvider: (SceneText) -> CTLine = SceneRenderer.line) {
        self.scene = scene
        self.payloadBytes = payloadBytes
        self.sourceRanges = sourceRanges; self.edgeRanges = edgeRanges; self.edgeLabels = edgeLabels
        acceptsInteraction = true
        drawings = scene.primitives.map(SceneRenderer.prepare)
        lines = scene.primitives.compactMap { primitive in
            if case let .text(span) = primitive { return (span, lineProvider(span)) }
            return nil
        }
    }
    private init(previous: PreparedScene) {
        scene = previous.scene; lines = previous.lines; drawings = previous.drawings; payloadBytes = previous.payloadBytes
        sourceRanges = [:]; edgeRanges = [:]; edgeLabels = previous.edgeLabels
        acceptsInteraction = false
    }
    public func withoutSourceInteraction() -> PreparedScene { PreparedScene(previous: self) }

    /// 优先返回命中点的非容器节点区域，仅在无具体子元素命中时才考虑容器。
    public func topHit(at point: CGPoint, includeContainer: Bool = true) -> SceneHit? {
        let containerRects = scene.primitives.compactMap { primitive -> CGRect? in
            guard case let .graphShape(rect, shape, _, _, _, _, _) = primitive, shape == "Container" else { return nil }
            return rect.cgRect
        }
        var containerMatch: SceneHit?
        for hit in scene.hitRegions where hit.rect.cgRect.contains(point) {
            if !containerRects.contains(hit.rect.cgRect) { return hit }
            if containerMatch == nil { containerMatch = hit }
        }
        return includeContainer ? containerMatch : nil
    }

    /// 命中连线标签或折线段（含点击容差），返回对应边的源码范围。
    public func edgeRange(at point: CGPoint, tolerance: CGFloat = 5) -> NSRange? {
        for primitive in scene.primitives.reversed() {
            if case let .labelBackground(id, rect, _) = primitive, rect.cgRect.contains(point) {
                return edgeRanges[id]
            }
            if case let .graphPath(id, _, points, _, _, _, _, _, _, _, _, _) = primitive {
                for (a, b) in zip(points, points.dropFirst()) {
                    let dx = b.x - a.x, dy = b.y - a.y, length = dx * dx + dy * dy
                    guard length > 0 else { continue }
                    let t = min(1, max(0, ((point.x - a.x) * dx + (point.y - a.y) * dy) / length))
                    if hypot(point.x - a.x - t * dx, point.y - a.y - t * dy) <= tolerance {
                        return edgeRanges[id]
                    }
                }
            }
        }
        return nil
    }
}

/// 不访问视图、文件或全局状态；所有坐标来自内核，原点为左上角。
public enum SceneRenderer {
    public static func font(for span: DiagramText) -> CTFont {
        let font: CTFont
        if span.fontFamily == "System Font" || span.fontFamily == ".AppleSystemUIFont" {
            font = CTFontCreateUIFontForLanguage(.system, span.fontSize, nil)!
        } else if span.fontFamily == "PingFang SC" {
            let suffix = span.fontWeight >= 550 ? "Semibold" : (span.fontWeight >= 450 ? "Medium" : "Regular")
            font = CTFontCreateWithName("PingFangSC-\(suffix)" as CFString, span.fontSize, nil)
        } else {
            font = CTFontCreateWithName(span.fontFamily as CFString, span.fontSize, nil)
        }
        // 与 Rust 的 OpenType wght / opsz 设置一致，避免系统默认光学尺寸带来的字宽差。
        let variations: [NSNumber: NSNumber] = [0x77676874: NSNumber(value: span.fontWeight),
                                               0x6f70737a: NSNumber(value: span.fontSize)]
        let descriptor = CTFontDescriptorCreateWithAttributes([
            kCTFontVariationAttribute: variations,
            // 单独保留 opsz 轴，关闭 CoreText 额外的尺寸相关字距度量。
            kCTFontOpticalSizeAttribute: 0,
            kCTFontCascadeListAttribute: [CTFontDescriptorCreateWithNameAndSize("PingFang SC" as CFString, span.fontSize)],
        ] as CFDictionary)
        return CTFontCreateCopyWithAttributes(font, span.fontSize, nil, descriptor)
    }

    public static func line(for span: DiagramText) -> CTLine {
        let font = font(for: span)
        var attributes: [NSAttributedString.Key: Any] = [
            NSAttributedString.Key(kCTFontAttributeName as String): font,
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): span.color.cgColor,
        ]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: span.text, attributes: attributes))
        let width = CTLineGetTypographicBounds(line, nil, nil, nil)
        if width > 0, span.width > 0, abs(width - span.width) > 0.01 {
            // 平台按 Rust 排版宽度绘制；字体实现差异只允许落在不可见的亚像素内。
            let scale = span.width / width
            var matrix = CGAffineTransform(scaleX: scale, y: span.fontFamily == "Apple Color Emoji" ? scale : 1)
            attributes[NSAttributedString.Key(kCTFontAttributeName as String)] = CTFontCreateCopyWithAttributes(font, span.fontSize, &matrix, nil)
            return CTLineCreateWithAttributedString(NSAttributedString(string: span.text, attributes: attributes))
        }
        return line
    }

    private static func path(_ points: [ScenePoint], closed: Bool = false) -> CGPath {
        let path = CGMutablePath()
        if let first = points.first {
            path.move(to: first.cgPoint)
            for point in points.dropFirst() { path.addLine(to: point.cgPoint) }
            if closed { path.closeSubpath() }
        }
        return path
    }

    private static func roundedPath(_ points: [ScenePoint], radius: Double) -> CGPath {
        let result = CGMutablePath()
        guard let first = points.first else { return result }
        result.move(to: first.cgPoint)
        if points.count > 2 {
            for i in 1..<(points.count - 1) {
                let a = points[i - 1], b = points[i], c = points[i + 1]
                let incoming = hypot(b.x - a.x, b.y - a.y), outgoing = hypot(c.x - b.x, c.y - b.y)
                let r = min(radius, incoming / 2, outgoing / 2)
                if r > 0.001 {
                    result.addLine(to: CGPoint(x: b.x + (a.x - b.x) * r / incoming, y: b.y + (a.y - b.y) * r / incoming))
                    result.addQuadCurve(to: CGPoint(x: b.x + (c.x - b.x) * r / outgoing, y: b.y + (c.y - b.y) * r / outgoing), control: b.cgPoint)
                } else { result.addLine(to: b.cgPoint) }
            }
        }
        if let last = points.last { result.addLine(to: last.cgPoint) }
        return result
    }

    private static func marker(_ kind: String, points: [ScenePoint], atStart: Bool, in context: CGContext) {
        guard kind != "None", points.count >= 2 else { return }
        let tip = atStart ? points[0] : points[points.count - 1]
        let next = atStart ? points[1] : points[points.count - 2]
        let length = hypot(tip.x - next.x, tip.y - next.y)
        guard length > 0 else { return }
        let ux = (tip.x - next.x) / length, uy = (tip.y - next.y) / length
        switch kind {
        case "Arrow":
            context.move(to: tip.cgPoint)
            context.addLine(to: CGPoint(x: tip.x - ux * 9 - uy * 4, y: tip.y - uy * 9 + ux * 4))
            context.addLine(to: CGPoint(x: tip.x - ux * 9 + uy * 4, y: tip.y - uy * 9 - ux * 4))
            context.closePath(); context.fillPath()
        case "Circle":
            let center = CGPoint(x: tip.x - ux * 4.25, y: tip.y - uy * 4.25)
            context.setLineWidth(1.5)
            context.addEllipse(in: CGRect(x: center.x - 3.5, y: center.y - 3.5, width: 7, height: 7))
            context.drawPath(using: .fillStroke)
        case "Cross":
            let cx = tip.x - ux * 5, cy = tip.y - uy * 5
            context.setLineWidth(1.5)
            for sign in [-1.0, 1.0] {
                context.move(to: CGPoint(x: cx - ux * 3 - uy * 3 * sign, y: cy - uy * 3 + ux * 3 * sign))
                context.addLine(to: CGPoint(x: cx + ux * 3 + uy * 3 * sign, y: cy + uy * 3 - ux * 3 * sign))
            }
            context.strokePath()
        default: break
        }
    }

    private static func safeRoundedRect(_ rect: CGRect, radius: Double) -> CGPath {
        guard rect.size.width > 0, rect.size.height > 0,
              rect.width.isFinite, rect.height.isFinite else { return CGMutablePath() }
        let r = max(0, min(radius.isNaN ? 0 : radius, rect.width / 2, rect.height / 2))
        return CGPath(roundedRect: rect, cornerWidth: r, cornerHeight: r, transform: nil)
    }

    /// CGPath 与裁剪包络在后台准备；窗口绘制只提交不可变几何。
    public static func prepare(_ primitive: ScenePrimitive) -> DiagramDrawing? {
        switch primitive {
        case let .roundedRect(rect, radius, _):
            return DiagramDrawing(bounds: rect.cgRect, paths: [safeRoundedRect(rect.cgRect, radius: radius)])
        case let .graphShape(rect, shape, outline, details, _, _, width):
            let body: CGPath
            if outline.isEmpty && (shape == "Rectangle" || shape == "Rounded") {
                body = safeRoundedRect(rect.cgRect, radius: 10)
            } else if outline.isEmpty && shape == "Stadium" {
                let radius = min(rect.width, rect.height) / 2
                body = safeRoundedRect(rect.cgRect, radius: radius)
            } else {
                body = path(outline, closed: true)
            }
            return DiagramDrawing(bounds: rect.cgRect.insetBy(dx: -width, dy: -width),
                                  paths: [body] + details.map { path($0) })
        case let .graphPath(_, radius, points, _, _, _, _, _, _, _, _, _):
            guard let first = points.first else { return nil }
            var minX = first.x, maxX = first.x, minY = first.y, maxY = first.y
            for point in points { minX = min(minX, point.x); maxX = max(maxX, point.x); minY = min(minY, point.y); maxY = max(maxY, point.y) }
            return DiagramDrawing(bounds: CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY).insetBy(dx: -12, dy: -12), paths: [roundedPath(points, radius: radius)])
        default: return nil
        }
    }

    public static func draw(_ prepared: PreparedScene, in context: CGContext, highlight: Highlight? = nil,
                            matches: [Highlight] = [], currentMatch: Highlight? = nil, includeText: Bool = true) {
        context.saveGState()
        let clip = context.boundingBoxOfClipPath
        for (index, primitive) in prepared.scene.primitives.enumerated() {
            switch primitive {
            case let .roundedRect(_, _, color):
                guard let drawing = prepared.drawings[index], drawing.bounds.intersects(clip) else { continue }
                context.setFillColor(color.cgColor)
                context.addPath(drawing.paths[0])
                context.fillPath()
            case let .line(from, to, width, color):
                let bounds = CGRect(x: min(from.x, to.x), y: min(from.y, to.y),
                                    width: abs(to.x - from.x), height: abs(to.y - from.y)).insetBy(dx: -width, dy: -width)
                guard bounds.intersects(clip) else { continue }
                context.setStrokeColor(color.cgColor)
                context.setLineWidth(width)
                context.move(to: from.cgPoint)
                context.addLine(to: to.cgPoint)
                context.strokePath()
            case let .graphShape(_, _, _, _, fill, stroke, width):
                guard let drawing = prepared.drawings[index], drawing.bounds.intersects(clip) else { continue }
                context.setFillColor(fill.cgColor)
                context.setStrokeColor(stroke.cgColor)
                context.setLineWidth(width)
                context.setLineDash(phase: 0, lengths: [])
                context.addPath(drawing.paths[0])
                let drawsStroke = width > 0 && stroke.a > 0
                context.drawPath(using: drawsStroke ? .fillStroke : .fill)
                if drawsStroke {
                    for detail in drawing.paths.dropFirst() { context.addPath(detail); context.strokePath() }
                }
            case let .labelBackground(_, rect, color):
                guard rect.cgRect.intersects(clip) else { continue }
                context.setFillColor(color.cgColor)
                context.fill(rect.cgRect)
            case let .graphPath(_, _, points, _, _, _, _, line, start, end, color, width):
                guard let drawing = prepared.drawings[index], drawing.bounds.intersects(clip) else { continue }
                context.setStrokeColor(color.cgColor)
                context.setFillColor(color.cgColor)
                context.setLineWidth(width)
                context.setLineJoin(.round)
                context.setLineCap(.round)
                context.setLineDash(phase: 0, lengths: line == "Dotted" ? [4, 4] : [])
                context.addPath(drawing.paths[0])
                context.strokePath()
                context.setLineDash(phase: 0, lengths: [])
                marker(start, points: points, atStart: true, in: context)
                marker(end, points: points, atStart: false, in: context)
            case .text: break
            }
        }
        for match in matches where match.rect.intersects(clip) { paint(match, in: context) }
        if let highlight, highlight.rect.intersects(clip) { paint(highlight, in: context) }
        if let currentMatch, currentMatch.rect.intersects(clip) {
            context.setStrokeColor(currentMatch.border)
            context.setLineWidth(2)
            context.addPath(safeRoundedRect(currentMatch.rect.insetBy(dx: -1, dy: -1), radius: 7))
            context.strokePath()
        }
        guard includeText else { context.restoreGState(); return }
        context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
        for (span, line) in prepared.lines {
            // 留足上下延伸与边缘字形的余量；长图只提交视口内的文字。
            let bounds = CGRect(x: span.baseline.x - 2, y: span.baseline.y - span.fontSize * 1.5,
                                width: span.width + 4, height: span.fontSize * 2)
            guard bounds.intersects(clip) else { continue }
            context.textPosition = CGPoint(x: span.baseline.x, y: span.baseline.y)
            CTLineDraw(line, context)
        }
        context.restoreGState()
    }

    private static func paint(_ highlight: Highlight, in context: CGContext) {
        let path = safeRoundedRect(highlight.rect, radius: 7)
        context.setFillColor(highlight.color)
        context.addPath(path)
        context.fillPath()
        context.setStrokeColor(highlight.border)
        context.setLineWidth(1)
        context.addPath(path)
        context.strokePath()
    }
}
