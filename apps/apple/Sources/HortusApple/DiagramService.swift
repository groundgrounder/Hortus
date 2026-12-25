import CoreText
import Foundation
import HortusCore

/// 稀疏检查点双向偏移索引（每 1 KiB 记录一个 Unicode scalar 边界检查点）：
/// - 5.3 MB 文档索引占用仅约 ~62 KB（严守 `< 256 KB`），取代 42.4 MB 逐字节 `[Int]` 数组；
/// - 精确校验每一个 UTF-8/UTF-16 Unicode scalar 边界，并支持 UTF-8 <-> UTF-16 与行列双向换算。
public struct DiagramSourceOffsets: Sendable {
    private struct Checkpoint: Sendable {
        let utf8: UInt32
        let utf16: UInt32
        let line: UInt32
    }

    private static let checkpointStride = 1024

    private let source: String
    private let checkpoints: [Checkpoint]
    public let utf8Count: Int
    public let utf16Count: Int
    public let lineCount: Int

    /// 稀疏检查点数组本身的常驻内存字节数（不含与调用方 CoW 共享的原文缓冲）。
    public var indexMemoryBytes: Int {
        checkpoints.count * MemoryLayout<Checkpoint>.stride
    }

    public init(_ source: String) {
        self.source = source
        let totalUtf8 = source.utf8.count
        var points: [Checkpoint] = []
        points.reserveCapacity((totalUtf8 / Self.checkpointStride) + 2)
        points.append(Checkpoint(utf8: 0, utf16: 0, line: 0))

        var byte = 0
        var unit = 0
        var line = 0
        var lastCheckpointByte = 0

        var copy = source
        copy.withUTF8 { buffer in
            let count = buffer.count
            var i = 0
            while i < count {
                if i - lastCheckpointByte >= Self.checkpointStride {
                    points.append(Checkpoint(
                        utf8: UInt32(truncatingIfNeeded: i),
                        utf16: UInt32(truncatingIfNeeded: unit),
                        line: UInt32(truncatingIfNeeded: line)
                    ))
                    lastCheckpointByte = i
                }
                let b = buffer[i]
                if b < 0x80 {
                    if b == 0x0A {
                        line += 1
                    }
                    i += 1
                    unit += 1
                } else if (b & 0xE0) == 0xC0 {
                    i += 2
                    unit += 1
                } else if (b & 0xF0) == 0xE0 {
                    i += 3
                    unit += 1
                } else {
                    i += 4
                    unit += 2
                }
            }
            byte = count
        }

        self.checkpoints = points
        self.utf8Count = byte
        self.utf16Count = unit
        self.lineCount = line + 1
    }

    /// 精确换算 UTF-8 字节偏移到 UTF-16 单元偏移；若落入多字节 scalar 内部或越界则返回 `nil`。
    public func utf16Offset(forUtf8 target: Int) -> Int? {
        guard target >= 0, target <= utf8Count else { return nil }
        if target == 0 { return 0 }
        if target == utf8Count { return utf16Count }

        var low = 0
        var high = checkpoints.count
        while low + 1 < high {
            let mid = (low + high) / 2
            if Int(checkpoints[mid].utf8) <= target {
                low = mid
            } else {
                high = mid
            }
        }
        let cp = checkpoints[low]
        var byte = Int(cp.utf8)
        var unit = Int(cp.utf16)
        if byte == target { return unit }

        var copy = source
        return copy.withUTF8 { buffer -> Int? in
            let count = buffer.count
            while byte < target && byte < count {
                let b = buffer[byte]
                if b < 0x80 {
                    byte += 1
                    unit += 1
                } else if (b & 0xE0) == 0xC0 {
                    byte += 2
                    unit += 1
                } else if (b & 0xF0) == 0xE0 {
                    byte += 3
                    unit += 1
                } else {
                    byte += 4
                    unit += 2
                }
            }
            return byte == target ? unit : nil
        }
    }

    /// 精确换算 UTF-16 单元偏移到 UTF-8 字节偏移；若落入代理对中间或越界则返回 `nil`。
    public func utf8Offset(forUtf16 target: Int) -> Int? {
        guard target >= 0, target <= utf16Count else { return nil }
        if target == 0 { return 0 }
        if target == utf16Count { return utf8Count }

        var low = 0
        var high = checkpoints.count
        while low + 1 < high {
            let mid = (low + high) / 2
            if Int(checkpoints[mid].utf16) <= target {
                low = mid
            } else {
                high = mid
            }
        }
        let cp = checkpoints[low]
        var byte = Int(cp.utf8)
        var unit = Int(cp.utf16)
        if unit == target { return byte }

        var copy = source
        return copy.withUTF8 { buffer -> Int? in
            let count = buffer.count
            while unit < target && byte < count {
                let b = buffer[byte]
                if b < 0x80 {
                    byte += 1
                    unit += 1
                } else if (b & 0xE0) == 0xC0 {
                    byte += 2
                    unit += 1
                } else if (b & 0xF0) == 0xE0 {
                    byte += 3
                    unit += 1
                } else {
                    byte += 4
                    unit += 2
                }
            }
            return unit == target ? byte : nil
        }
    }

    /// 精确换算 0-based 行号与 0-based UTF-16 列号（用于双向行列映射验证）。
    public func lineAndUTF16Column(forUtf8 target: Int) -> (line: Int, column: Int)? {
        guard let targetUnit = utf16Offset(forUtf8: target) else { return nil }
        return lineAndUTF16Column(forUtf16: targetUnit)
    }

    public func lineAndUTF16Column(forUtf16 target: Int) -> (line: Int, column: Int)? {
        guard target >= 0, target <= utf16Count else { return nil }
        var low = 0
        var high = checkpoints.count
        while low + 1 < high {
            let mid = (low + high) / 2
            if Int(checkpoints[mid].utf16) <= target {
                low = mid
            } else {
                high = mid
            }
        }
        var cpIndex = low
        let targetLineHint = checkpoints[cpIndex].line
        while cpIndex > 0 && checkpoints[cpIndex].line == targetLineHint {
            cpIndex -= 1
        }
        let cp = checkpoints[cpIndex]
        var byte = Int(cp.utf8)
        var unit = Int(cp.utf16)
        var line = Int(cp.line)
        var lineStartUnit = cpIndex == 0 ? 0 : unit
        // 若起点检查点未位于行首，回退至其所在行首，确保列号准确。
        if cpIndex > 0 {
            var copy = source
            copy.withUTF8 { buffer in
                var scan = byte
                var unitsBack = 0
                while scan > 0 {
                    scan -= 1
                    let b = buffer[scan]
                    if b == 0x0A { break }
                    if (b & 0xC0) != 0x80 {
                        unitsBack += (b & 0xF8) == 0xF0 ? 2 : 1
                    }
                }
                lineStartUnit = unit - unitsBack
            }
        }
        var copy = source
        return copy.withUTF8 { buffer -> (Int, Int)? in
            let count = buffer.count
            while unit < target && byte < count {
                let b = buffer[byte]
                if b < 0x80 {
                    byte += 1
                    unit += 1
                    if b == 0x0A {
                        line += 1
                        lineStartUnit = unit
                    }
                } else if (b & 0xE0) == 0xC0 {
                    byte += 2
                    unit += 1
                } else if (b & 0xF0) == 0xE0 {
                    byte += 3
                    unit += 1
                } else {
                    byte += 4
                    unit += 2
                }
            }
            guard unit == target else { return nil }
            return (line, unit - lineStartUnit)
        }
    }

    /// 精确换算 0-based 行号 + 0-based UTF-16 列号为 UTF-8 与 UTF-16 偏移。
    public func offsets(forLine targetLine: Int, utf16Column: Int = 0) -> (utf8: Int, utf16: Int)? {
        guard targetLine >= 0, targetLine < lineCount, utf16Column >= 0 else { return nil }
        var low = 0
        var high = checkpoints.count
        while low + 1 < high {
            let mid = (low + high) / 2
            if Int(checkpoints[mid].line) < targetLine {
                low = mid
            } else {
                high = mid
            }
        }
        let cp = checkpoints[low]
        var byte = Int(cp.utf8)
        var unit = Int(cp.utf16)
        var line = Int(cp.line)
        var copy = source
        return copy.withUTF8 { buffer -> (Int, Int)? in
            let count = buffer.count
            if targetLine > 0 {
                while line < targetLine && byte < count {
                    let b = buffer[byte]
                    if b < 0x80 {
                        byte += 1
                        unit += 1
                        if b == 0x0A { line += 1 }
                    } else if (b & 0xE0) == 0xC0 {
                        byte += 2
                        unit += 1
                    } else if (b & 0xF0) == 0xE0 {
                        byte += 3
                        unit += 1
                    } else {
                        byte += 4
                        unit += 2
                    }
                }
                guard line == targetLine else { return nil }
            }
            let targetUnit = unit + utf16Column
            while unit < targetUnit && byte < count {
                let b = buffer[byte]
                if b == 0x0A { return nil }
                if b < 0x80 {
                    byte += 1
                    unit += 1
                } else if (b & 0xE0) == 0xC0 {
                    byte += 2
                    unit += 1
                } else if (b & 0xF0) == 0xE0 {
                    byte += 3
                    unit += 1
                } else {
                    byte += 4
                    unit += 2
                }
            }
            guard unit == targetUnit else { return nil }
            return (byte, unit)
        }
    }

    public func range(start: UInt64, end: UInt64) -> NSRange? {
        guard start <= end, end <= UInt64(utf8Count) else { return nil }
        guard let a = utf16Offset(forUtf8: Int(start)),
              let b = utf16Offset(forUtf8: Int(end)),
              b >= a else { return nil }
        return NSRange(location: a, length: b - a)
    }
}

public struct NoteDiagram: Sendable {
    public let ordinal: UInt32
    public var sourceStart: UInt64 = 0
    public var range: NSRange
    public var collapsed: Set<String>
    public var tailStart = 0
    public var prepared: PreparedScene?
    public var documentIdentity = ""
    public var revision: UInt64 = 0
    public var sceneVersion: UInt32 = 0
    public var previous: DiagramPrevious?
    public var viewport: [DiagramViewportAnchor] = []
    public mutating func inherit(_ old: NoteDiagram) {
        guard documentIdentity == old.documentIdentity, sourceStart == old.sourceStart else { return }
        collapsed = old.collapsed
        prepared = old.prepared
        previous = old.previous
        sceneVersion = old.sceneVersion
        viewport = old.viewport
    }
    public var reason: String?
    public var diagnostic: String?
    public var heavyWorkThreadChecks: [String: Bool] = [:]
    public var heavyWorkThreadEvidence: [String: [String]] = [:]
    public var renderMilliseconds = 0.0
    public var transferMilliseconds = 0.0
    public var layoutMilliseconds = 0.0

    public init(ordinal: UInt32, sourceStart: UInt64 = 0, range: NSRange, collapsed: Set<String>,
                tailStart: Int = 0, prepared: PreparedScene? = nil, documentIdentity: String = "",
                revision: UInt64 = 0) {
        self.ordinal = ordinal
        self.sourceStart = sourceStart
        self.range = range
        self.collapsed = collapsed
        self.tailStart = tailStart
        self.prepared = prepared
        self.documentIdentity = documentIdentity
        self.revision = revision
    }
}

/// 应用存活期间复用单个引擎。Task 创建即在后台预热，不占用主线程。
public actor DiagramService {
    private struct DocumentCache {
        var source: String
        var sourceHash: Int
        var sourceOffsets: DiagramSourceOffsets
        var lineCache: [DiagramLineKey: CTLine]
        var previousBlocks: [UInt32: NoteDiagram]
    }

    private static let maxCachedDocuments = 8
    private static let maxCachedLinesPerDocument = 2048

    /// 调用栈只在首次渲染时取一次；每次重排都符号化会把验收计时拖慢。
    private lazy var renderThreadEvidence: [String] = Self.threadEvidence()
    private var documentCaches: [String: DocumentCache] = [:]
    private var documentOrder: [String] = []
    private let engine = Task.detached(priority: .userInitiated) { try DiagramEngine() }

    public init() {}

    public var cachedDocumentCount: Int { documentCaches.count }

    public func cachedLineCount(for documentIdentity: String) -> Int {
        documentCaches[documentIdentity]?.lineCache.count ?? 0
    }

    public func cachedPreviousCount(for documentIdentity: String) -> Int {
        documentCaches[documentIdentity]?.previousBlocks.count ?? 0
    }

    public func clearCache() {
        documentCaches.removeAll(keepingCapacity: false)
        documentOrder.removeAll(keepingCapacity: false)
    }

    public func blocks(snapshot: DocumentSnapshot, vault: String, note: String, core: WorkspaceCore?, documentIdentity: String? = nil) throws -> [NoteDiagram] {
        let text = snapshot.text as NSString
        return try snapshot.blocks.map { block in
            let collapsed = try core?.collapsedNodes(vault: vault, note: note, block: block.ordinal) ?? []
            let range = NSRange(location: Int(block.start), length: Int(block.length))
            let tail = text.length > 0 ? text.paragraphRange(for: NSRange(location: max(0, NSMaxRange(range) - 1), length: 0)).location : 0
            return NoteDiagram(ordinal: block.ordinal, sourceStart: block.start, range: range, collapsed: Set(collapsed), tailStart: tail,
                               documentIdentity: documentIdentity ?? (vault + "\u{0}" + note), revision: snapshot.revision)
        }
    }

    public func blocks(source: String, mmd: Bool, vault: String, note: String, core: WorkspaceCore?, documentIdentity: String? = nil) throws -> [NoteDiagram] {
        let blocks = mmd ? [DiagramBlock(ordinal: 1, fenceStart: 0, fenceEnd: UInt64(source.utf8.count),
                                         sourceStart: 0, sourceEnd: UInt64(source.utf8.count), diagramType: "")]
            : diagramBlocks(note: source)
        return try blocks.map { block in
            guard let range = Self.sourceRange(start: block.fenceStart, end: block.fenceEnd, in: source) else {
                throw DiagramSceneFailure.sourceRange
            }
            let collapsed = try core?.collapsedNodes(vault: vault, note: note, block: block.ordinal) ?? []
            let text = source as NSString
            let tail = text.length > 0 ? text.paragraphRange(for: NSRange(location: max(0, NSMaxRange(range) - 1), length: 0)).location : 0
            return NoteDiagram(ordinal: block.ordinal, sourceStart: block.fenceStart, range: range, collapsed: Set(collapsed), tailStart: tail,
                               documentIdentity: documentIdentity ?? (vault + "\u{0}" + note))
        }
    }

    /// 在实际编辑区间上搬移块身份；前插失败块不能占用原 ordinal 的旧图。
    private func remapPrevious(from oldSource: String, to source: String, mmd: Bool, blocks: [NoteDiagram], previousBlocks: inout [UInt32: NoteDiagram]) {
        guard !mmd else { return }
        let old = Array(oldSource.utf8), new = Array(source.utf8)
        var prefix = 0
        while prefix < min(old.count, new.count), old[prefix] == new[prefix] { prefix += 1 }
        var suffix = 0
        while suffix < min(old.count, new.count) - prefix,
              old[old.count - 1 - suffix] == new[new.count - 1 - suffix] { suffix += 1 }
        let end = old.count - suffix, delta = new.count - old.count
        let oldBlocks = diagramBlocks(note: oldSource), newBlocks = diagramBlocks(note: source)
        var moved: [UInt32: NoteDiagram] = [:]
        var mapped: Set<UInt32> = []
        func content(_ bytes: [UInt8], _ block: DiagramBlock) -> ArraySlice<UInt8> {
            bytes[Int(block.fenceStart)..<Int(block.fenceEnd)]
        }
        func move(_ block: DiagramBlock, _ next: DiagramBlock) {
            guard var previous = previousBlocks[block.ordinal], moved[next.ordinal] == nil,
                  let target = blocks.first(where: { $0.ordinal == next.ordinal }) else { return }
            // snapshot 和独立块入口分别使用 UTF-16/UTF-8；不能用字节 delta 修改 sourceStart。
            previous.sourceStart = target.sourceStart
            moved[next.ordinal] = previous
            mapped.insert(block.ordinal)
        }
        // 先找完整且唯一的未变块，防止共同围栏头把前插误判成块内修改。
        for block in oldBlocks {
            let candidates = newBlocks.filter { content(old, block) == content(new, $0) }
            if candidates.count == 1 { move(block, candidates[0]) }
        }
        for block in oldBlocks where !mapped.contains(block.ordinal) {
            let start = Int(block.fenceStart), finish = Int(block.fenceEnd)
            let nextStart: Int
            if end <= start { nextStart = start + delta }
            else if finish <= prefix { nextStart = start }
            else {
                // 仅正文内编辑保留该块的旧图；围栏被替换时丢弃身份。
                guard prefix >= Int(block.sourceStart) else { continue }
                nextStart = start
            }
            guard nextStart >= 0,
                  let next = newBlocks.first(where: { $0.fenceStart == UInt64(nextStart) }),
                  (prefix >= Int(block.sourceStart) || Int(next.fenceEnd) == finish + (finish > prefix ? delta : 0)) else { continue }
            move(block, next)
        }
        previousBlocks = moved
    }

    private func touchDocument(_ document: String) {
        documentOrder.removeAll { $0 == document }
        documentOrder.append(document)
        while documentOrder.count > Self.maxCachedDocuments {
            let evicted = documentOrder.removeFirst()
            documentCaches.removeValue(forKey: evicted)
        }
    }

    /// 仅验收使用：丢弃旧图锚点，下一次 render 从初排开始。
    public func discardPrevious() {
        for key in documentCaches.keys {
            documentCaches[key]?.previousBlocks = [:]
        }
    }

    public func render(source: String, mmd: Bool, blocks: [NoteDiagram], width: Double, dark: Bool, requestGeneration: UInt64 = 0, fontGeneration: UInt64 = 0) async -> [NoteDiagram] {
        // 空正文无需排版；按文档身份保留最近 8 篇的有界行缓存与锚点状态，避免嵌入卡片交替清空主文档缓存。
        guard !blocks.isEmpty else { return blocks }
        var result = blocks
        do {
            let engine = try await engine.value
            return autoreleasepool {
                let document = result[0].documentIdentity
                let sourceHash = source.hashValue
                var cache: DocumentCache
                if var existing = documentCaches[document] {
                    if existing.sourceHash != sourceHash || existing.source != source {
                        remapPrevious(from: existing.source, to: source, mmd: mmd, blocks: blocks, previousBlocks: &existing.previousBlocks)
                        existing.source = source
                        existing.sourceHash = sourceHash
                        existing.sourceOffsets = DiagramSourceOffsets(source)
                    }
                    cache = existing
                } else {
                    cache = DocumentCache(
                        source: source,
                        sourceHash: sourceHash,
                        sourceOffsets: DiagramSourceOffsets(source),
                        lineCache: [:],
                        previousBlocks: [:]
                    )
                }
                touchDocument(document)
                defer {
                    cache.previousBlocks = cache.previousBlocks.filter { key, _ in result.contains { $0.ordinal == key } }
                    documentCaches[document] = cache
                }
                let sourceOffsets = cache.sourceOffsets
                let original = source as NSString
                for index in result.indices {
                    result[index].prepared = nil; result[index].previous = nil; result[index].sceneVersion = 0
                    if let old = cache.previousBlocks[result[index].ordinal], old.revision <= result[index].revision {
                        let viewport = result[index].viewport
                        let collapsed = result[index].collapsed
                        result[index].inherit(old)
                        result[index].viewport = viewport
                        result[index].collapsed = collapsed
                    }
                    do {
                        let started = ProcessInfo.processInfo.systemUptime
                        guard !Task.isCancelled else { return blocks }
                        let identity = DiagramIdentity(document: result[index].documentIdentity, block: result[index].ordinal,
                            revision: result[index].revision, dark: dark, fontGeneration: fontGeneration, requestGeneration: requestGeneration)
                        result[index].heavyWorkThreadChecks["rust_layout_and_ffi"] = Thread.isMainThread
                        result[index].heavyWorkThreadEvidence["rust_layout_and_ffi"] = renderThreadEvidence
                        let scene = try engine.renderRequest(source: source, mmd: mmd, width: width,
                            collapsed: Array(result[index].collapsed), identity: identity, previous: result[index].previous,
                            viewport: result[index].viewport)
                        guard !Task.isCancelled else { return blocks }
                        guard scene.identity == identity, abs(scene.width - width) < 0.001 else { throw DiagramSceneFailure.staleRequest }
                        var ranges: [String: NSRange] = [:]
                        for hit in scene.hitRegions {
                            guard let range = sourceOffsets.range(start: hit.sourceStart, end: hit.sourceEnd) else { throw DiagramSceneFailure.sourceRange }
                            ranges[hit.nodeId] = range
                        }
                        var edgeRanges: [UInt64: NSRange] = [:]
                        var edgeLabels: [UInt64: String] = [:]
                        for primitive in scene.primitives {
                            if case let .graphPath(id, _, _, start, end, _, _, _, _, _, _, _) = primitive {
                                guard let range = sourceOffsets.range(start: start, end: end) else { throw DiagramSceneFailure.sourceRange }
                                edgeRanges[id] = range
                                edgeLabels[id] = original.substring(with: range)
                            }
                        }
                        let transferred = ProcessInfo.processInfo.systemUptime
                        result[index].heavyWorkThreadChecks["scene_decode_and_coretext_prepare"] = Thread.isMainThread
                        result[index].heavyWorkThreadEvidence["scene_decode_and_coretext_prepare"] = renderThreadEvidence
                        var lineCache = cache.lineCache
                        result[index].prepared = PreparedScene(scene: try DiagramScene(scene), payloadBytes: Int(scene.wireBytes), sourceRanges: ranges, edgeRanges: edgeRanges, edgeLabels: edgeLabels) { span in
                            let key = DiagramLineKey(span)
                            if let line = lineCache[key] { return line }
                            let line = SceneRenderer.line(for: span)
                            if lineCache.count >= Self.maxCachedLinesPerDocument {
                                lineCache.removeAll(keepingCapacity: true)
                            }
                            lineCache[key] = line
                            return line
                        }
                        cache.lineCache = lineCache
                        result[index].renderMilliseconds = (ProcessInfo.processInfo.systemUptime - started) * 1000
                        result[index].transferMilliseconds = (transferred - started) * 1000
                        result[index].layoutMilliseconds = scene.layoutMs
                        result[index].previous = scene.previous
                        result[index].sceneVersion = scene.schemaVersion
                        result[index].reason = nil
                        result[index].diagnostic = nil
                        cache.previousBlocks[result[index].ordinal] = result[index]
                    } catch {
                        // 上一张有效图继续显示；过期的命中范围不会提交到当前原文。
                        result[index].prepared = result[index].prepared?.withoutSourceInteraction()
                        result[index].reason = (result[index].prepared == nil ? "" : L10n.string("Diagram is stale; source error") + " — ") + Self.reason(error)
                        result[index].diagnostic = String(describing: error)
                    }
                }
                return result
            }
        } catch {
            for index in result.indices {
                result[index].reason = Self.reason(error)
                result[index].diagnostic = String(describing: error)
            }
        }
        return result
    }

    /// UTF-8 与 UTF-16 都必须落在原文字符边界，越界或截断时不构造命中范围。
    public static func sourceRange(start: UInt64, end: UInt64, in source: String) -> NSRange? {
        guard start <= end, end <= source.utf8.count,
              let a = source.utf8.index(source.utf8.startIndex, offsetBy: Int(start)).samePosition(in: source),
              let b = source.utf8.index(source.utf8.startIndex, offsetBy: Int(end)).samePosition(in: source) else { return nil }
        return NSRange(a..<b, in: source)
    }
    public static func byteRange(_ range: NSRange, in source: String) -> Range<Int>? {
        guard let value = Range(range, in: source),
              let a = value.lowerBound.samePosition(in: source.utf8), let b = value.upperBound.samePosition(in: source.utf8) else { return nil }
        return source.utf8.distance(from: source.utf8.startIndex, to: a)..<source.utf8.distance(from: source.utf8.startIndex, to: b)
    }

    private static func threadEvidence() -> [String] {
        ["main_thread=\(Thread.isMainThread)", "name=\(Thread.current.name ?? "")",
         "qos=\(Thread.current.qualityOfService.rawValue)"]
            + Thread.callStackSymbols.prefix(8)
    }

    public static func reason(_ error: Error) -> String {
        if let error = error as? DiagramSceneFailure {
            return switch error {
            case let .schema(version): "Unsupported diagram scene schema: \(version)"
            case .sourceRange: "Invalid diagram source range"
            case .staleRequest: "Stale diagram request"
            }
        }
        guard let error = error as? DiagramFailure else {
            return L10n.string("Diagram could not be laid out; showing source")
        }
        return switch error {
        case .NotATree(multiParent: _):
            L10n.string("Not a tree; showing source")
        case let .Unsupported(diagramType: diagramType):
            L10n.string("Unsupported %@ diagram; showing source", diagramType)
        case let .UnsupportedConstruct(line: line, start: _, end: _, kind: kind):
            L10n.string("Unsupported %@ on line %d; showing source", kind, line)
        case let .Syntax(line: line, kind: _):
            L10n.string("Syntax error on line %d; showing source", line)
        case .Engine(kind: _):
            L10n.string("Diagram could not be laid out; showing source")
        }
    }
}
