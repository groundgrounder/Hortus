import AppKit
import HortusApple
import HortusCore

/// 基于共享 Rust 内核的统一文件分类、图标与无障碍语义辅助。
enum HortusFile {
    /// 全部受支持的 13 种文件扩展名（大小写不敏感）。
    nonisolated static let supportedExtensions: [String] = [
        "md", "markdown", "mkd", "mdown", "mkdn", "mmd", "txt", "yaml", "yml", "toml", "json",
        "csv", "tsv",
    ]

    nonisolated static func kind(for path: String) -> FileKind? {
        fileKindForPath(path: path)
    }

    /// 轻量编辑模式文件类别：放行隐藏目录、点开头文件名及按显示/规范路径判定的符号链接。
    nonisolated static func standaloneKind(for path: String, canonicalPath: String? = nil) -> FileKind? {
        standaloneFileKindForPath(path: path)
            ?? canonicalPath.flatMap { standaloneFileKindForPath(path: $0) }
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

    nonisolated static func isStandaloneSupported(_ path: String, canonicalPath: String? = nil) -> Bool {
        standaloneKind(for: path, canonicalPath: canonicalPath) != nil
    }

    nonisolated static func syntaxLanguage(for path: String) -> String? {
        syntaxLanguageForPath(path: path)
    }

    /// 单文件后缀优先的词法语言判定：优先显示路径扩展名，再回退规范路径扩展名。
    nonisolated static func standaloneSyntaxLanguage(for path: String, canonicalPath: String? = nil) -> String? {
        standaloneSyntaxLanguageForPath(path: path)
            ?? canonicalPath.flatMap { standaloneSyntaxLanguageForPath(path: $0) }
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
        highlight(text: text, syntaxLanguage: HortusFile.syntaxLanguage(for: path))
    }

    nonisolated static func highlight(text: String, syntaxLanguage: String?) -> (spans: [CodeSyntaxSpan], degraded: Bool) {
        guard !text.isEmpty, let language = syntaxLanguage else {
            return ([], false)
        }
        if exceedsHighlightGuardrail(text) {
            return ([], true)
        }
        return (CodeSyntaxHighlighter.highlight(code: text, language: language), false)
    }

    @MainActor
    static func font(size: Double, codeFont: String? = nil) -> NSFont {
        AppFonts.codeFont(family: codeFont, size: size, weight: .regular)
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
    static func baseAttributes(fontSize: Double, codeFont: String? = nil) -> [NSAttributedString.Key: Any] {
        [
            .font: font(size: fontSize, codeFont: codeFont),
            .foregroundColor: CodeSyntaxPalette.dynamicBaseTextColor,
            .paragraphStyle: paragraphStyle(fontSize: fontSize),
        ]
    }
}

extension L10n {
    /// macOS 层补充单文件与新内核错误码的本地化映射，不改动共享 apps/apple 层。
    static func macError(_ error: Error) -> String {
        if let coreError = error as? CoreError,
           case let .Failure(kind) = coreError {
            return macErrorKey(kind)
        }
        return L10n.error(error)
    }

    static func macErrorKey(_ key: String) -> String {
        switch key {
        case "vault.file_too_large":
            return string("This text file exceeds the 4 MB size limit")
        case "document.missing":
            return string("The file was deleted or moved")
        case "document.not_file":
            return string("The selected item is not a file")
        case "document.unsupported_file":
            return string("This file format is not supported")
        case "config.body_font_invalid":
            return string("The body font name is invalid")
        case "config.code_font_invalid":
            return string("The code font name is invalid")
        case "external_editor.preset_invalid":
            return string("External editor preset is invalid.")
        case "external_editor.command_missing":
            return string("Enter an editor command.")
        case "external_editor.command_not_absolute":
            return string("Editor command with a path must be absolute.")
        case "external_editor.file_placeholder_missing":
            return string("Arguments must include {file}.")
        case "external_editor.invalid_argument":
            return string("Editor arguments contain invalid characters.")
        case "external_editor.not_found":
            return string("Editor command was not found.")
        case "external_editor.not_executable":
            return string("Editor command is not executable.")
        case "external_editor.not_configured":
            return string("Using system default for unsupported code files")
        default:
            return L10n.errorKey(key)
        }
    }
}
