import AppKit
import Darwin
import Foundation
import HortusApple
import HortusCore
import UniformTypeIdentifiers

/// 轻量窗路径展示格式化纯函数：文件名与将 `$HOME` 折为 `~` 的缩短父目录。
enum StandalonePathFormatting {
    /// 与 Rust `std::fs::canonicalize` 一致的真实规范路径（在 macOS 上保留 `/private/var`、`/private/tmp` 前缀）。
    nonisolated static func realPath(for path: String) -> String? {
        var buffer = [CChar](repeating: 0, count: Int(PATH_MAX))
        guard Darwin.realpath(path, &buffer) != nil else { return nil }
        let bytes = buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }
        return String(decoding: bytes, as: UTF8.self)
    }

    nonisolated static func displayFileName(for path: String) -> String {
        let name = URL(fileURLWithPath: path).lastPathComponent
        return name.isEmpty ? path : name
    }

    nonisolated static func shortenedParentDirectory(
        for path: String,
        homeDirectory: String = NSHomeDirectory()
    ) -> String {
        let parent = URL(fileURLWithPath: path).deletingLastPathComponent().path
        guard !homeDirectory.isEmpty else { return parent }
        let normalizedHome = homeDirectory.hasSuffix("/") && homeDirectory.count > 1
            ? String(homeDirectory.dropLast())
            : homeDirectory
        if parent == normalizedHome { return "~" }
        if parent.hasPrefix(normalizedHome + "/") {
            return "~" + parent.dropFirst(normalizedHome.count)
        }
        return parent
    }
}

/// 命令行位置参数解析器：提取文件/目录目标并兼容既有 `--*` 选项与 macOS 系统启动参数。
enum OpenTargetParser {
    nonisolated static func parse(
        arguments: [String],
        currentDirectory: String = FileManager.default.currentDirectoryPath
    ) -> [URL] {
        guard arguments.count > 1 else { return [] }
        let cwdURL = URL(fileURLWithPath: currentDirectory, isDirectory: true)
        var results: [URL] = []
        var positionalOnly = false
        var index = 1
        while index < arguments.count {
            let arg = arguments[index]
            index += 1
            if !positionalOnly {
                if arg == "--" {
                    positionalOnly = true
                    continue
                }
                if arg.hasPrefix("--") || arg.hasPrefix("-psn_") {
                    continue
                }
                if arg.hasPrefix("-NS") || arg.hasPrefix("-Apple") {
                    // LaunchServices / Xcode 注入的 Cocoa 启动参数通常带一个值（如 -AppleLanguages (zh-Hans)）。
                    if index < arguments.count && !arguments[index].hasPrefix("-") {
                        index += 1
                    }
                    continue
                }
                if arg.hasPrefix("-") && arg != "-" {
                    continue
                }
            }
            if let url = resolveTargetURL(arg, relativeTo: cwdURL) {
                results.append(url)
            }
        }
        return results
    }

    nonisolated static func resolveTargetURL(_ raw: String, relativeTo cwdURL: URL) -> URL? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if trimmed.hasPrefix("file://"), let parsed = URL(string: trimmed), parsed.isFileURL {
            return parsed.standardizedFileURL
        }
        if trimmed.hasPrefix("~/") || trimmed == "~" {
            let expanded = (trimmed as NSString).expandingTildeInPath
            return URL(fileURLWithPath: expanded).standardizedFileURL
        }
        if trimmed.hasPrefix("/") {
            return URL(fileURLWithPath: trimmed).standardizedFileURL
        }
        return URL(fileURLWithPath: trimmed, relativeTo: cwdURL).standardizedFileURL
    }

    /// 显式文件夹或自动化检查启动参数（仍走既有主窗启动流）。
    nonisolated static func hasExplicitFolderOrInspectionLaunch(arguments: [String]) -> Bool {
        arguments.dropFirst().contains { arg in
            if arg == "--empty" || arg.hasPrefix("--vault=") || arg.hasPrefix("--note=") { return true }
            #if DEBUG
            if arg.hasPrefix("--settings-inspection=") || arg.hasPrefix("--sidebar-inspection=")
                || arg.hasPrefix("--split-inspection=") || arg.hasPrefix("--source-nav-inspection=")
                || arg.hasPrefix("--reading-inspection=") || arg.hasPrefix("--edit-inspection=")
                || arg.hasPrefix("--diagram-inspection=") || arg.hasPrefix("--diagram-scroll-stability=")
                || arg.hasPrefix("--toolbar-inspection=") || arg.hasPrefix("--terminal-inspection=")
                || arg.hasPrefix("--terminal-idle=") || arg.hasPrefix("--about-snapshot=")
                || arg.hasPrefix("--metrics=") || arg.hasPrefix("--search-performance=")
                || arg.hasPrefix("--multi-window-inspection=") || arg.hasPrefix("--check-vault-lifecycle=")
                || arg.hasPrefix("--editor-command-inspection=") { return true }
            return arg.hasPrefix("--tool-tabs-inspection=") || arg.hasPrefix("--tool-label-inspection=")
                || arg.hasPrefix("--file-ops-inspection=") || arg.hasPrefix("--agent-")
                || arg.hasPrefix("--diagram-focus-inspection=") || arg.hasPrefix("--knowledge-ui-inspection=")
                || arg.hasPrefix("--embeds-inspection=") || arg.hasPrefix("--terminal-font-inspection=")
                || arg.hasPrefix("--send-to-terminal-inspection=") || arg == "--inspect-fullscreen"
                || arg == "--inspect-fullscreen-top"
            #else
            return false
            #endif
        }
    }
}

/// 统一打开路由的明确结果，便于生产错误汇总与专项单测断言。
enum OpenRouteOutcome: Equatable {
    case activatedFolderWindow(recordID: String)
    case openedFolderWindow(recordID: String)
    case routedToVaultTab(recordID: String, relativePath: String)
    case activatedStandaloneWindow(controllerID: String)
    case openedStandaloneWindow(controllerID: String)
    case failed(path: String, message: String)
}

/// 「打开文件…」面板代理：仅允许浏览目录与选择 10 种受支持扩展名的文件（含点开头文件与符号链接）。
@MainActor
final class OpenFilePanelDelegate: NSObject, NSOpenSavePanelDelegate {
    func panel(_ sender: Any, shouldEnable url: URL) -> Bool {
        var isDir: ObjCBool = false
        if FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir), isDir.boolValue {
            return true
        }
        return HortusFile.isStandaloneSupported(url.path)
    }
}

/// 统一打开路由器：Finder 双击 / Dock 拖拽 / CLI 参数 / 「打开文件…」/ 冲突副本共用唯一判定链路。
@MainActor
enum OpenRouter {
    /// 逐一路由传入目标，顺序遵循：目录 → 命中已开文件夹窗转标签 → 命中已开轻量窗激活去重 → 新建独立轻量窗。
    @discardableResult
    static func route(
        urls: [URL],
        in application: ApplicationWorkspace,
        presentAlerts: Bool = true
    ) async -> [OpenRouteOutcome] {
        guard !urls.isEmpty else { return [] }
        await application.bootstrapCoreIfNeeded()
        var outcomes: [OpenRouteOutcome] = []
        var failures: [(path: String, message: String)] = []
        for url in urls where url.isFileURL {
            let outcome = await routeSingle(path: url.path, in: application)
            outcomes.append(outcome)
            if case let .failed(path, message) = outcome {
                failures.append((path, message))
            }
        }
        if presentAlerts, !failures.isEmpty {
            application.presentOpenFailures(failures)
        }
        return outcomes
    }

    @discardableResult
    static func routeSingle(
        path rawPath: String,
        in application: ApplicationWorkspace
    ) async -> OpenRouteOutcome {
        await application.bootstrapCoreIfNeeded()
        guard let core = application.core else {
            return .failed(path: rawPath, message: L10n.string("Operation failed"))
        }

        // 保留显示路径（不展开符号链接），以便符号链接如 alias.md -> raw_note 保持原后缀语义。
        let displayPath = URL(fileURLWithPath: rawPath).standardizedFileURL.path

        // 1. 目录：命中已开文件夹窗则激活，否则新建/复用文件夹窗。
        var isDirectory: ObjCBool = false
        if FileManager.default.fileExists(atPath: displayPath, isDirectory: &isDirectory),
           isDirectory.boolValue {
            let existed = application.existingFolderWindow(matchingDirectory: displayPath)
            if let record = await application.openFolderInOpenQueue(displayPath) {
                return existed != nil
                    ? .activatedFolderWindow(recordID: record.id)
                    : .openedFolderWindow(recordID: record.id)
            }
            return .failed(path: displayPath, message: L10n.string("Operation failed"))
        }

        // 2. 文件命中任意已开文件夹窗口的可见合法文件 → 激活该文件夹窗口并打开/聚焦对应标签页。
        let liveFolders = application.liveFolderRecordsByRecency
        for record in liveFolders {
            guard let vaultRoot = record.workspace.root else { continue }
            if let relative = resolveVaultRelativePath(vault: vaultRoot, filePath: displayPath) {
                let targetRecord = application.owner(of: relative, from: record.workspace) ?? record
                targetRecord.workspace.openNote(relative)
                application.activate(targetRecord)
                return .routedToVaultTab(recordID: targetRecord.id, relativePath: relative)
            }
        }

        // 3. 规范路径（或显示路径）已存在于某个轻量窗 → 直接激活去重，不重复建窗。
        let probedCanonical: String? = StandalonePathFormatting.realPath(for: displayPath)
        if let existing = application.existingStandaloneRecord(displayPath: displayPath, canonicalPath: probedCanonical) {
            application.activateStandalone(existing)
            return .activatedStandaloneWindow(controllerID: existing.id)
        }

        // 4. 在后台打开单文件 Rust 会话（提前校验存在性、后缀、4 MB 上限与权限），成功后再建独立轻量窗。
        let openResult: Result<(DocumentSession, DocumentUpdate, String, String), Error> = await Task.detached {
            Result {
                let session = try core.openStandaloneDocument(path: displayPath)
                let initial = try session.initial()
                let canonical = session.canonicalPath()
                let parent = session.parentDir()
                return (session, initial, canonical, parent)
            }
        }.value

        switch openResult {
        case .failure(let error):
            return .failed(path: displayPath, message: L10n.macError(error))
        case .success(let (session, initial, canonicalPath, parentDir)):
            // 并发打开同一规范文件（含经符号链接）时二次去重。
            if let existing = application.existingStandaloneRecord(displayPath: displayPath, canonicalPath: canonicalPath) {
                application.activateStandalone(existing)
                return .activatedStandaloneWindow(controllerID: existing.id)
            }
            let io = DocumentIO(session: session, url: URL(fileURLWithPath: canonicalPath))
            let document = NoteDocument(
                io: io,
                initial: initial,
                prepareSourceStyles: true,
                standaloneDisplayPath: displayPath
            )
            // 轻量编辑模式统一默认直接进入编辑态。
            document.reading = false
            let controller = StandaloneDocumentController(
                application: application,
                core: core,
                displayPath: displayPath,
                canonicalPath: canonicalPath,
                parentDir: parentDir,
                document: document,
                fontSize: application.fontSize,
                bodyFont: application.bodyFont,
                codeFont: application.codeFont
            )
            application.registerStandaloneController(controller)
            return .openedStandaloneWindow(controllerID: controller.id)
        }
    }
}
