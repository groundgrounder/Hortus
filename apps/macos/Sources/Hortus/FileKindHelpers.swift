import AppKit
import HortusApple
import HortusCore

/// 基于共享 Rust 内核的统一文件分类、图标与无障碍语义辅助。
enum HortusFile {
    nonisolated static func kind(for path: String) -> FileKind? {
        fileKindForPath(path: path)
    }

    nonisolated static func isPlainText(_ path: String) -> Bool {
        kind(for: path) == .plainText
    }

    nonisolated static func isMermaid(_ path: String) -> Bool {
        kind(for: path) == .mermaid
    }

    nonisolated static func isMarkdown(_ path: String) -> Bool {
        kind(for: path) == .markdown
    }

    /// 文档视图有效类别：未绑定路径的独立编辑视图默认按 Markdown 处理，与 Rust `State::file_kind` 兜底一致。
    nonisolated static func isMarkdownDocument(_ path: String) -> Bool {
        (kind(for: path) ?? .markdown) == .markdown
    }

    nonisolated static func isSupported(_ path: String) -> Bool {
        kind(for: path) != nil
    }

    nonisolated static func syntaxLanguage(for path: String) -> String? {
        syntaxLanguageForPath(path: path)
    }

    nonisolated static func symbolName(for entry: TreeEntry) -> String {
        symbolName(forPath: entry.path, isDirectory: entry.directory)
    }

    nonisolated static func symbolName(forPath path: String, isDirectory: Bool) -> String {
        if isDirectory { return "folder" }
        switch kind(for: path) {
        case .markdown:
            return "doc.text"
        case .mermaid:
            return "point.3.connected.trianglepath.dotted"
        case .plainText:
            return syntaxLanguage(for: path) != nil ? "curlybraces" : "doc.plaintext"
        case nil:
            return "doc.text"
        }
    }

    @MainActor
    static func accessibilityTypeName(for entry: TreeEntry) -> String {
        accessibilityTypeName(forPath: entry.path, isDirectory: entry.directory)
    }

    @MainActor
    static func accessibilityTypeName(forPath path: String, isDirectory: Bool) -> String {
        if isDirectory { return L10n.string("Folder") }
        switch kind(for: path) {
        case .plainText:
            return L10n.string("Text file")
        case .markdown, .mermaid, nil:
            return L10n.string("Note")
        }
    }
}

/// 伴随纯文本文件的统一等宽排版、轻量词法高亮与大文件/超长单行降级护栏。
enum PlainTextStyling {
    nonisolated static let maxHighlightLength = 128 * 1024
    nonisolated static let maxHighlightLineLength = 16 * 1024

    /// 正文总长度超过 128 KiB 或存在单行超过 16 KiB 时，自动降级为纯净等宽正文色。
    nonisolated static func exceedsHighlightGuardrail(_ text: String) -> Bool {
        let utf8 = text.utf8
        if utf8.count > maxHighlightLength || text.utf16.count > maxHighlightLength {
            return true
        }
        var currentLineBytes = 0
        for byte in utf8 {
            if byte == 0x0A {
                currentLineBytes = 0
            } else {
                currentLineBytes += 1
                if currentLineBytes > maxHighlightLineLength {
                    return true
                }
            }
        }
        return false
    }

    nonisolated static func highlight(text: String, path: String) -> (spans: [CodeSyntaxSpan], degraded: Bool) {
        guard !text.isEmpty, let language = HortusFile.syntaxLanguage(for: path) else {
            return ([], false)
        }
        if exceedsHighlightGuardrail(text) {
            return ([], true)
        }
        return (CodeSyntaxHighlighter.highlight(code: text, language: language), false)
    }

    @MainActor
    static func font(size: Double) -> NSFont {
        NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
    }

    @MainActor
    static func paragraphStyle(fontSize: Double) -> NSParagraphStyle {
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineSpacing = max(4, (fontSize * 0.36).rounded())
        paragraph.paragraphSpacingBefore = 0
        paragraph.paragraphSpacing = 0
        return paragraph
    }

    @MainActor
    static func baseAttributes(fontSize: Double) -> [NSAttributedString.Key: Any] {
        [
            .font: font(size: fontSize),
            .foregroundColor: CodeSyntaxPalette.dynamicBaseTextColor,
            .paragraphStyle: paragraphStyle(fontSize: fontSize),
        ]
    }
}

extension L10n {
    /// macOS 层补充新内核错误码的本地化映射，不改动共享 apps/apple 层。
    static func macError(_ error: Error) -> String {
        if let coreError = error as? CoreError,
           case let .Failure(kind) = coreError,
           kind == "vault.file_too_large" {
            return string("This text file exceeds the 4 MB size limit")
        }
        return L10n.error(error)
    }
}
