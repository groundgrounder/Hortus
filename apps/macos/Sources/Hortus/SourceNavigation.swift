import AppKit
import Foundation
import HortusApple
import HortusCore
import os

/// 目标行号定位请求（1-based 闭区间 `startLine...endLine`，可选列号）。
struct SourceLineReveal: Equatable, Sendable {
    let startLine: Int
    let endLine: Int
    let column: Int?

    init(startLine: Int, endLine: Int? = nil, column: Int? = nil) {
        let clampedStart = max(1, startLine)
        let clampedEnd = max(clampedStart, endLine ?? clampedStart)
        self.startLine = clampedStart
        self.endLine = clampedEnd
        self.column = column.flatMap { $0 >= 1 ? $0 : nil }
    }
}

/// 纯函数行号换算：将 1-based 行号区间安全钳位至文档总行数并换算为 UTF-16 `NSRange`。
/// 对重复查询缓存行首偏移数组（按文本长度与内容校验，支持二分反查行号），避免 5 MB 长文反复全量扫行。
enum SourceLineUtilities {
    private struct CachedLineIndex: Sendable {
        let text: String
        let totalLength: Int
        /// 每行的起止范围 `(start, contentEnd)`（UTF-16 单元，不含末尾换行符）。
        let lineStarts: [Int]
        let lineContentEnds: [Int]
    }

    private nonisolated static let cacheLock = OSAllocatedUnfairLock<[CachedLineIndex]>(initialState: [])
    private nonisolated static let maxCachedDocuments = 4

    private nonisolated static func lineIndex(for text: String) -> CachedLineIndex {
        if let hit = cacheLock.withLock({ entries -> CachedLineIndex? in
            entries.first(where: { $0.text == text })
        }) {
            return hit
        }

        let ns = text as NSString
        let totalLength = ns.length
        var starts: [Int] = []
        var contentEnds: [Int] = []
        if totalLength == 0 {
            starts = [0]
            contentEnds = [0]
        } else {
            starts.reserveCapacity(max(16, totalLength / 48))
            contentEnds.reserveCapacity(max(16, totalLength / 48))
            var offset = 0
            while offset < totalLength {
                var lineStart = 0
                var lineEnd = 0
                var contentsEnd = 0
                ns.getLineStart(&lineStart, end: &lineEnd, contentsEnd: &contentsEnd,
                                for: NSRange(location: offset, length: 0))
                starts.append(lineStart)
                contentEnds.append(max(lineStart, contentsEnd))
                if lineEnd <= offset { break }
                offset = lineEnd
            }
            let lastUnit = ns.character(at: totalLength - 1)
            if lastUnit == 0x0A || lastUnit == 0x0D {
                starts.append(totalLength)
                contentEnds.append(totalLength)
            }
            if starts.isEmpty {
                starts = [0]
                contentEnds = [totalLength]
            }
        }
        let built = CachedLineIndex(
            text: text,
            totalLength: totalLength,
            lineStarts: starts,
            lineContentEnds: contentEnds
        )
        cacheLock.withLock { entries in
            entries.removeAll { $0.text == text }
            entries.append(built)
            if entries.count > maxCachedDocuments {
                entries.removeFirst(entries.count - maxCachedDocuments)
            }
        }
        return built
    }

    nonisolated static func utf16Range(
        for reveal: SourceLineReveal,
        in text: String
    ) -> (range: NSRange, clampedStartLine: Int, clampedEndLine: Int, totalLines: Int) {
        if text.isEmpty {
            return (NSRange(location: 0, length: 0), 1, 1, 1)
        }
        let index = lineIndex(for: text)
        let totalLines = index.lineStarts.count
        let startIdx = min(max(0, reveal.startLine - 1), totalLines - 1)
        let endIdx = min(max(startIdx, reveal.endLine - 1), totalLines - 1)
        let startLoc = index.lineStarts[startIdx]
        let endLoc = index.lineContentEnds[endIdx]
        return (
            NSRange(location: startLoc, length: max(0, endLoc - startLoc)),
            startIdx + 1,
            endIdx + 1,
            totalLines
        )
    }

    /// 1-based 行号二分反查（O(log L)），复用缓存的行首偏移数组。
    nonisolated static func oneBasedLineNumber(atUTF16Offset offset: Int, in text: String) -> Int {
        guard !text.isEmpty else { return 1 }
        let index = lineIndex(for: text)
        let clamped = min(max(0, offset), index.totalLength)
        var low = 0
        var high = index.lineStarts.count
        while low + 1 < high {
            let mid = (low + high) / 2
            if index.lineStarts[mid] <= clamped {
                low = mid
            } else {
                high = mid
            }
        }
        return low + 1
    }
}

/// 非交互短时行高亮覆盖视图：绝不修改 `NSTextStorage` 或置脏文档，适配浅色/深色/高对比度并柔和淡出。
@MainActor
final class LineRevealHighlightView: NSView {
    private var fadeTask: Task<Void, Never>?
    private var generation: UInt64 = 0
    #if DEBUG
    var targetDisplayRange: NSRange?
    #endif

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.cornerRadius = 4
        layer?.masksToBounds = true
        isHidden = true
        alphaValue = 0
    }

    required init?(coder: NSCoder) {
        nil
    }

    /// 永不拦截鼠标点击或选区拖拽。
    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }

    func show(
        rect: CGRect,
        dark: Bool,
        increasedContrast: Bool,
        holdDuration: Duration = .milliseconds(1200),
        fadeDuration: TimeInterval = 0.55
    ) {
        fadeTask?.cancel()
        generation &+= 1
        let token = generation

        let accent = NSColor.controlAccentColor
        let fillAlpha: CGFloat
        if increasedContrast {
            fillAlpha = dark ? 0.34 : 0.24
        } else {
            fillAlpha = dark ? 0.24 : 0.16
        }
        layer?.backgroundColor = accent.withAlphaComponent(fillAlpha).cgColor
        if increasedContrast {
            layer?.borderWidth = 1
            layer?.borderColor = accent.withAlphaComponent(dark ? 0.72 : 0.65).cgColor
        } else {
            layer?.borderWidth = 0
            layer?.borderColor = nil
        }

        frame = rect
        isHidden = false
        alphaValue = 1
        needsDisplay = true

        guard fadeDuration > 0 else { return }
        fadeTask = Task { @MainActor [weak self] in
            do {
                try await Task.sleep(for: holdDuration)
            } catch {
                return
            }
            guard let self, self.generation == token else { return }
            NSAnimationContext.runAnimationGroup({ context in
                context.duration = fadeDuration
                context.timingFunction = CAMediaTimingFunction(name: .easeOut)
                self.animator().alphaValue = 0
            }, completionHandler: { [weak self] in
                Task { @MainActor [weak self] in
                    guard let self, self.generation == token else { return }
                    self.isHidden = true
                    #if DEBUG
                    self.targetDisplayRange = nil
                    #endif
                }
            })
        }
    }

    func cancel() {
        fadeTask?.cancel()
        fadeTask = nil
        generation &+= 1
        isHidden = true
        alphaValue = 0
        #if DEBUG
        targetDisplayRange = nil
        #endif
    }
}

/// 统一外部启动与系统打开派发器（由 `ApplicationWorkspace` 持有，单测可注入测试桩，绝不拉起真实外部应用）。
@MainActor
final class SourceNavigationDispatcher {
    var launchExternalEditor: (String, [String]) throws -> Void = { executable, args in
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = args
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
    }

    var openExternalURL: (URL) -> Bool = { url in
        NSWorkspace.shared.open(url)
    }

    var openSystemDefaultFile: (URL) -> Bool = { url in
        NSWorkspace.shared.open(url)
    }

    /// 测试或调用方可注入登录 PATH；为 `nil` 时后台调用 `LoginShellEnvironment.resolvedPath()`。
    var loginPathOverride: String?
}

/// 统一源码导航结果，供界面提示与专项单测精确断言。
enum SourceNavigationOutcome: Equatable {
    case openedExternalURL(String)
    case revealedSameDocument(line: SourceLineReveal?, heading: String?)
    case openedVaultNote(path: String, line: SourceLineReveal?, heading: String?)
    case openedStandaloneFile(path: String, line: SourceLineReveal?, heading: String?)
    case launchedExternalEditor(executable: String, args: [String])
    case openedSystemDefault(path: String)
    case blockedExecutable(reason: String)
    case blockedUnsafeScheme(String)
    case failed(String)
}

/// 统一源码链接与双链导航器：收口阅读态、编辑态、源码态、Mermaid 图内、轻量单文件窗与 Agent 侧栏全部点击入口。
@MainActor
enum SourceNavigator {
    static func lineReveal(from resolution: SourceLinkResolutionInfo) -> SourceLineReveal? {
        guard let start = resolution.startLine, start >= 1 else { return nil }
        return SourceLineReveal(
            startLine: Int(start),
            endLine: resolution.endLine.map(Int.init),
            column: resolution.column.map(Int.init)
        )
    }

    @discardableResult
    static func openSourceLink(
        rawLink: String,
        sourceFilePath: String,
        vaultWorkspace: Workspace? = nil,
        standaloneController: StandaloneDocumentController? = nil,
        application: ApplicationWorkspace
    ) async -> SourceNavigationOutcome {
        await application.bootstrapCoreIfNeeded()
        let vaultRoot = vaultWorkspace?.root
        let editorConfigured = application.externalEditorConfigured
        let resolution = await Task.detached {
            resolveSourceLink(
                rawLink: rawLink,
                sourceFilePath: sourceFilePath,
                vaultRoot: vaultRoot,
                externalEditorConfigured: editorConfigured
            )
        }.value
        return await dispatch(
            resolution: resolution,
            displayTarget: rawLink,
            vaultWorkspace: vaultWorkspace,
            standaloneController: standaloneController,
            application: application
        )
    }

    @discardableResult
    static func openWikiLink(
        sourcePath: String,
        target: String,
        heading: String?,
        vaultWorkspace: Workspace? = nil,
        standaloneController: StandaloneDocumentController? = nil,
        application: ApplicationWorkspace
    ) async -> SourceNavigationOutcome {
        await application.bootstrapCoreIfNeeded()
        let editorConfigured = application.externalEditorConfigured
        if let handle = vaultWorkspace?.context?.handle {
            let resolution = await Task.detached {
                handle.resolveWikiSourceLink(
                    sourcePath: sourcePath,
                    rawTarget: target,
                    rawHeading: heading,
                    externalEditorConfigured: editorConfigured
                )
            }.value
            return await dispatch(
                resolution: resolution,
                displayTarget: target,
                vaultWorkspace: vaultWorkspace,
                standaloneController: standaloneController,
                application: application
            )
        }
        // 单文件轻量窗无全库索引时，将 `[[target#heading]]` 退化为相对/同文源码链接解析。
        let raw = if let heading, !heading.isEmpty {
            target.isEmpty ? "#\(heading)" : "\(target)#\(heading)"
        } else {
            target
        }
        let sourceFilePath = standaloneController?.displayPath ?? sourcePath
        return await openSourceLink(
            rawLink: raw,
            sourceFilePath: sourceFilePath,
            vaultWorkspace: vaultWorkspace,
            standaloneController: standaloneController,
            application: application
        )
    }

    static func dispatch(
        resolution: SourceLinkResolutionInfo,
        displayTarget: String,
        vaultWorkspace: Workspace?,
        standaloneController: StandaloneDocumentController?,
        application: ApplicationWorkspace
    ) async -> SourceNavigationOutcome {
        let reveal = lineReveal(from: resolution)
        let heading = resolution.heading?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanHeading = heading?.isEmpty == false ? heading : nil

        func showNotice(_ message: String) {
            if let vaultWorkspace {
                vaultWorkspace.showKnowledgeMessage(message)
            } else if let standaloneController {
                standaloneController.showNotice(message)
            }
        }

        switch resolution.kind {
        case "external_url":
            guard let rawURL = resolution.resolvedPath, let url = URL(string: rawURL) else {
                let msg = L10n.string("Unable to open link")
                showNotice(msg)
                return .failed(msg)
            }
            if application.sourceNavigation.openExternalURL(url) {
                return .openedExternalURL(rawURL)
            }
            let msg = L10n.string("Unable to open link")
            showNotice(msg)
            return .failed(msg)

        case "same_document":
            if let vaultWorkspace, let currentPath = vaultWorkspace.current?.path {
                if let reveal {
                    vaultWorkspace.openNoteAtLine(path: currentPath, reveal: reveal)
                } else if let cleanHeading {
                    vaultWorkspace.openResolvedLink(path: currentPath, heading: cleanHeading)
                }
                return .revealedSameDocument(line: reveal, heading: cleanHeading)
            }
            if let standaloneController {
                if let reveal {
                    standaloneController.revealLineRange(reveal)
                } else if let cleanHeading {
                    standaloneController.revealHeadingTitle(cleanHeading)
                }
                return .revealedSameDocument(line: reveal, heading: cleanHeading)
            }
            let msg = L10n.string("Unable to open link")
            showNotice(msg)
            return .failed(msg)

        case "vault_note":
            guard let relPath = resolution.vaultRelativePath else {
                let msg = L10n.string("Unable to open link")
                showNotice(msg)
                return .failed(msg)
            }
            if let vaultWorkspace {
                if let reveal {
                    vaultWorkspace.openNoteAtLine(path: relPath, reveal: reveal)
                } else {
                    vaultWorkspace.openResolvedLink(path: relPath, heading: cleanHeading)
                }
                return .openedVaultNote(path: relPath, line: reveal, heading: cleanHeading)
            }
            // 无当前文件夹窗时，尝试路由到匹配该规范路径的已开文件夹窗或单文件窗。
            if let resolvedPath = resolution.resolvedPath {
                return await openAsStandaloneOrVault(
                    path: resolvedPath,
                    reveal: reveal,
                    heading: cleanHeading,
                    application: application,
                    showNotice: showNotice
                )
            }
            let msg = L10n.string("Unable to open link")
            showNotice(msg)
            return .failed(msg)

        case "standalone_file":
            guard let targetPath = resolution.resolvedPath else {
                let msg = L10n.string("Unable to open link")
                showNotice(msg)
                return .failed(msg)
            }
            return await openAsStandaloneOrVault(
                path: targetPath,
                reveal: reveal,
                heading: cleanHeading,
                application: application,
                showNotice: showNotice
            )

        case "external_file":
            guard let targetPath = resolution.resolvedPath else {
                let msg = L10n.string("Unable to open link")
                showNotice(msg)
                return .failed(msg)
            }
            if application.externalEditorConfigured, let core = application.core {
                let loginPath: String?
                if let override = application.sourceNavigation.loginPathOverride {
                    loginPath = override
                } else {
                    loginPath = await LoginShellEnvironment.resolvedPath()
                }
                let startLine = resolution.startLine
                let endLine = resolution.endLine
                let column = resolution.column
                let launchResult: Result<ExternalEditorLaunchInfo, Error> = await Task.detached {
                    Result {
                        try core.prepareExternalEditorLaunch(
                            filePath: targetPath,
                            startLine: startLine,
                            endLine: endLine,
                            column: column,
                            loginPath: loginPath
                        )
                    }
                }.value
                switch launchResult {
                case let .success(launch):
                    do {
                        try application.sourceNavigation.launchExternalEditor(launch.executable, launch.args)
                        return .launchedExternalEditor(executable: launch.executable, args: launch.args)
                    } catch {
                        let msg = L10n.string("Unable to open file in external editor: %@", error.localizedDescription)
                        showNotice(msg)
                        return .failed(msg)
                    }
                case let .failure(error):
                    let detail = L10n.macError(error)
                    let msg = L10n.string("Unable to open file in external editor: %@", detail)
                    showNotice(msg)
                    return .failed(msg)
                }
            } else {
                let url = URL(fileURLWithPath: targetPath)
                if application.sourceNavigation.openSystemDefaultFile(url) {
                    return .openedSystemDefault(path: targetPath)
                }
                let msg = L10n.string("Unable to open file with system default application")
                showNotice(msg)
                return .failed(msg)
            }

        case "blocked_executable":
            let reason = resolution.reason ?? "executable_without_editor"
            let msg: String
            if reason == "binary_or_bundle" {
                msg = L10n.string("Binary or application files cannot be opened from links.")
            } else {
                msg = L10n.string("Executable files cannot be opened directly. Configure an external editor in Settings.")
            }
            showNotice(msg)
            return .blockedExecutable(reason: reason)

        case "unsafe_scheme":
            let scheme = resolution.reason ?? ""
            let msg = L10n.string("This link scheme is not supported.")
            showNotice(msg)
            return .blockedUnsafeScheme(scheme)

        case "ambiguous":
            let msg = L10n.string(
                "Several notes match “%@”: %@",
                displayTarget,
                resolution.candidates.prefix(3).joined(separator: ", ")
            )
            showNotice(msg)
            return .failed(msg)

        case "not_a_file":
            let msg = L10n.string("This link points to a folder, not a file.")
            showNotice(msg)
            return .failed(msg)

        case "not_found":
            let label = resolution.reason ?? displayTarget
            let msg = L10n.string("File not found: %@", label)
            showNotice(msg)
            return .failed(msg)

        default:
            let msg = L10n.string("Unable to open link")
            showNotice(msg)
            return .failed(msg)
        }
    }

    private static func openAsStandaloneOrVault(
        path: String,
        reveal: SourceLineReveal?,
        heading: String?,
        application: ApplicationWorkspace,
        showNotice: (String) -> Void
    ) async -> SourceNavigationOutcome {
        let outcome = await OpenRouter.routeSingle(path: path, in: application)
        switch outcome {
        case let .routedToVaultTab(recordID, relativePath):
            if let record = application.record(recordID) {
                if let reveal {
                    record.workspace.openNoteAtLine(path: relativePath, reveal: reveal)
                } else if let heading {
                    record.workspace.openResolvedLink(path: relativePath, heading: heading)
                }
            }
            return .openedVaultNote(path: relativePath, line: reveal, heading: heading)

        case let .openedStandaloneWindow(controllerID),
             let .activatedStandaloneWindow(controllerID):
            if let controller = application.standaloneRecords.first(where: { $0.id == controllerID }) {
                if let reveal {
                    controller.revealLineRange(reveal)
                } else if let heading {
                    controller.revealHeadingTitle(heading)
                }
            }
            return .openedStandaloneFile(path: path, line: reveal, heading: heading)

        case let .failed(_, message):
            showNotice(message)
            return .failed(message)

        case .activatedFolderWindow, .openedFolderWindow:
            let msg = L10n.string("This link points to a folder, not a file.")
            showNotice(msg)
            return .failed(msg)
        }
    }
}
