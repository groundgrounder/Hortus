import Foundation
import HortusApple
import SwiftUI

/// 输入区附加到下一次发送的一次性上下文芯片（对齐 Linux `context_chips.rs` 并保留 macOS 选区行号）。
enum AgentContextChip: Identifiable, Equatable, Sendable {
    case activeNote(relpath: String)
    case selection(sourcePath: String?, text: String, lineRange: ClosedRange<Int>?)

    var id: String {
        switch self {
        case let .activeNote(relpath):
            return "note:\(relpath)"
        case .selection:
            return "selection"
        }
    }

    var symbolName: String {
        switch self {
        case .activeNote:
            return "doc.text"
        case .selection:
            return "text.quote"
        }
    }

    @MainActor
    var compactLabel: String {
        switch self {
        case let .activeNote(relpath):
            let name = URL(fileURLWithPath: relpath).lastPathComponent
            return name.isEmpty ? relpath : name
        case let .selection(_, text, _):
            let count = max(1, AgentContextChips.visibleCharacterCount(text))
            return L10n.string("Selection (%d chars)", Int32(clamping: count))
        }
    }

    var tooltip: String {
        switch self {
        case let .activeNote(relpath):
            return relpath
        case let .selection(sourcePath, text, lineRange):
            let preview = AgentContextChips.collapsedTooltipPreview(text)
            let header = AgentContextChips.formattedSourceHeader(sourcePath: sourcePath, lineRange: lineRange)
            if let header, !header.isEmpty {
                return "\(header)\n\(preview)"
            }
            return preview
        }
    }

    @MainActor
    var badge: AgentContextBadge {
        AgentContextBadge(
            id: id,
            symbolName: symbolName,
            label: compactLabel,
            tooltip: tooltip
        )
    }
}

/// 展示在用户消息气泡顶部的只读紧凑上下文徽标（绝不倾倒原始 `[Context]` 前导语）。
struct AgentContextBadge: Identifiable, Equatable, Sendable {
    let id: String
    let symbolName: String
    let label: String
    let tooltip: String
}

/// 上下文芯片去重、替换、格式化与结构化前导语拼装纯函数集。
enum AgentContextChips {
    private static let tooltipPreviewMaxChars = 160

    /// 添加当前笔记相对路径芯片；为空或同路径已存在时返回 `false`，不重复追加。
    @discardableResult
    nonisolated static func addActiveNote(
        to chips: inout [AgentContextChip],
        relpath: String
    ) -> Bool {
        let normalized = relpath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else { return false }
        let exists = chips.contains { chip in
            if case let .activeNote(existing) = chip {
                return existing == normalized
            }
            return false
        }
        guard !exists else { return false }
        chips.append(.activeNote(relpath: normalized))
        return true
    }

    /// 添加或原位替换选区芯片；正文为空或来源/正文/行号与现有选区完全一致时返回 `false`。
    @discardableResult
    nonisolated static func addSelection(
        to chips: inout [AgentContextChip],
        sourcePath: String?,
        text: String,
        lineRange: ClosedRange<Int>? = nil
    ) -> Bool {
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return false
        }
        let cleanSource = sourcePath?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .nilIfEmpty
        let next = AgentContextChip.selection(
            sourcePath: cleanSource,
            text: text,
            lineRange: lineRange
        )
        if let index = chips.firstIndex(where: {
            if case .selection = $0 { return true }
            return false
        }) {
            if chips[index] == next { return false }
            chips[index] = next
            return true
        }
        chips.append(next)
        return true
    }

    nonisolated static func visibleCharacterCount(_ text: String) -> Int {
        text.unicodeScalars.filter { scalar in
            !(scalar.value <= 0x1F || (0x7F...0x9F).contains(scalar.value))
        }.count
    }

    nonisolated static func collapsedTooltipPreview(_ text: String) -> String {
        let collapsed = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if collapsed.count <= tooltipPreviewMaxChars {
            return collapsed
        }
        return String(collapsed.prefix(tooltipPreviewMaxChars)) + "…"
    }

    nonisolated static func formattedLineRange(_ range: ClosedRange<Int>) -> String {
        if range.lowerBound == range.upperBound {
            return "L\(range.lowerBound)"
        }
        return "L\(range.lowerBound)-L\(range.upperBound)"
    }

    nonisolated static func formattedSourceHeader(
        sourcePath: String?,
        lineRange: ClosedRange<Int>?
    ) -> String? {
        let cleanPath = sourcePath?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        switch (cleanPath, lineRange) {
        case let (path?, range?):
            return "\(path) (\(formattedLineRange(range)))"
        case let (path?, nil):
            return path
        case let (nil, range?):
            return formattedLineRange(range)
        case (nil, nil):
            return nil
        }
    }
}

/// 将已附加的上下文芯片拼装为清晰结构化 `[Context]` Markdown 前导语提交给引擎；
/// 芯片为空时原样返回 `userText`，不做任何包装。
nonisolated func composePromptWithContext(
    chips: [AgentContextChip],
    userText: String
) -> String {
    guard !chips.isEmpty else { return userText }

    var out = "[Context]\n"
    for chip in chips {
        switch chip {
        case let .activeNote(relpath):
            out += "- Note: `\(relpath)`\n"
        case let .selection(sourcePath, text, lineRange):
            let cleanPath = sourcePath?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
            switch (cleanPath, lineRange) {
            case let (path?, range?):
                out += "- Selection (`\(path)`, \(AgentContextChips.formattedLineRange(range))):\n"
            case let (path?, nil):
                out += "- Selection (`\(path)`):\n"
            case let (nil, range?):
                out += "- Selection (\(AgentContextChips.formattedLineRange(range))):\n"
            case (nil, nil):
                out += "- Selection:\n"
            }

            var normalized = text
                .replacingOccurrences(of: "\r\n", with: "\n")
                .replacingOccurrences(of: "\r", with: "\n")
            if normalized.hasSuffix("\n") {
                normalized.removeLast()
            }
            for line in normalized.split(separator: "\n", omittingEmptySubsequences: false) {
                if line.isEmpty {
                    out += ">\n"
                } else {
                    out += "> \(line)\n"
                }
            }
        }
    }
    out += "\n---\n\n"
    out += userText
    return out
}

/// 输入区与用户消息气泡共用的轻量自适应折行流式布局（窄侧栏下自然折行零裁切）。
struct AgentChipFlowLayout: SwiftUI.Layout {
    var horizontalSpacing: CGFloat = 6
    var verticalSpacing: CGFloat = 4

    func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        let maxWidth = proposal.width ?? .greatestFiniteMagnitude
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowHeight: CGFloat = 0
        var usedWidth: CGFloat = 0

        for subview in subviews {
            let cappedProposal = ProposedViewSize(
                width: maxWidth.isFinite ? maxWidth : nil,
                height: nil
            )
            let size = subview.sizeThatFits(cappedProposal)
            if x > 0 && x + size.width > maxWidth {
                x = 0
                y += rowHeight + verticalSpacing
                rowHeight = 0
            }
            usedWidth = max(usedWidth, x + size.width)
            x += size.width + horizontalSpacing
            rowHeight = max(rowHeight, size.height)
        }
        return CGSize(
            width: maxWidth.isFinite ? maxWidth : usedWidth,
            height: subviews.isEmpty ? 0 : y + rowHeight
        )
    }

    func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        let maxWidth = bounds.width
        var x = bounds.minX
        var y = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(ProposedViewSize(width: maxWidth, height: nil))
            if x > bounds.minX && x + size.width > bounds.maxX + 0.5 {
                x = bounds.minX
                y += rowHeight + verticalSpacing
                rowHeight = 0
            }
            subview.place(
                at: CGPoint(x: x, y: y),
                anchor: .topLeading,
                proposal: ProposedViewSize(width: min(size.width, maxWidth), height: size.height)
            )
            x += size.width + horizontalSpacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
