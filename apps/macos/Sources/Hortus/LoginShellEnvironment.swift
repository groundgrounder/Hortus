import Darwin
import Foundation

/// 登录 shell PATH 与代理环境变量的一次性只读探测。
///
/// 从 Finder 或程序坞启动时，`launchd` 传入的 PATH 只有系统目录，且不会继承终端代理变量；
/// 这里在后台运行一次 `$SHELL -lc`（进程内仅探测一次、最多等 1.5 秒），
/// 同步读取 `$PATH` 以及 `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`/`NO_PROXY`（含小写等价项）；
/// 超时、失败、空值或非零退出都回退为空值，由调用方按优先级降级处理。
enum LoginShellEnvironment {
    struct Snapshot: Equatable, Sendable {
        let path: String?
        let proxyEnvironment: [String: String]

        nonisolated static let empty = Snapshot(path: nil, proxyEnvironment: [:])
    }

    nonisolated static let proxyKeys: [String] = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ]

    private nonisolated static let beginMarker = "__HORTUS_LOGIN_ENV_BEGIN__"
    private nonisolated static let endMarker = "__HORTUS_LOGIN_ENV_END__"
    private nonisolated static let probeCommand =
        "printf '\\n__HORTUS_LOGIN_ENV_BEGIN__\\n"
        + "PATH=%s\\n"
        + "HTTP_PROXY=%s\\nHTTPS_PROXY=%s\\nALL_PROXY=%s\\nNO_PROXY=%s\\n"
        + "http_proxy=%s\\nhttps_proxy=%s\\nall_proxy=%s\\nno_proxy=%s\\n"
        + "__HORTUS_LOGIN_ENV_END__\\n' "
        + "\"${PATH:-}\" "
        + "\"${HTTP_PROXY:-}\" \"${HTTPS_PROXY:-}\" \"${ALL_PROXY:-}\" \"${NO_PROXY:-}\" "
        + "\"${http_proxy:-}\" \"${https_proxy:-}\" \"${all_proxy:-}\" \"${no_proxy:-}\""

    private static let cache = Cache()

    /// 进程内只探测一次；重复打开设置或启动 Agent 不再运行 shell。
    static func resolvedEnvironment() async -> Snapshot {
        await cache.value()
    }

    /// 进程内只探测一次；重复打开设置或启动 Agent 不再运行 shell。
    static func resolvedPath() async -> String? {
        await cache.value().path
    }

    #if DEBUG
    /// 自检注入的三种状态：未提供、提供有效值、显式提供空值（不运行 shell）。
    enum InjectedPath: Equatable {
        case absent
        case path(String?)
    }

    /// `--settings-login-path=<PATH>` 只存在于 Debug 构建。
    nonisolated static func injectedPath(arguments: [String]) -> InjectedPath {
        let prefix = "--settings-login-path="
        guard let raw = arguments.first(where: { $0.hasPrefix(prefix) }) else {
            return .absent
        }
        let value = String(raw.dropFirst(prefix.count))
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return .path(value.isEmpty ? nil : value)
    }
    #endif

    private actor Cache {
        private var resolved: Snapshot?

        func value() async -> Snapshot {
            if let resolved { return resolved }
            let snapshot = await Task.detached(priority: .utility) { probeSnapshot() }.value
            resolved = snapshot
            return snapshot
        }
    }

    /// 解析单次登录 shell 探测输出（忽略启动脚本前置打印，仅解析末尾哨兵块）。
    nonisolated static func parseProbeOutput(_ text: String) -> Snapshot {
        guard let beginRange = text.range(of: beginMarker, options: .backwards) else {
            return .empty
        }
        let afterBegin = text[beginRange.upperBound...]
        let body: Substring
        if let endRange = afterBegin.range(of: endMarker) {
            body = afterBegin[..<endRange.lowerBound]
        } else {
            body = afterBegin
        }

        let allowedProxyKeys = Set(proxyKeys)
        var resolvedPath: String?
        var proxyEnv: [String: String] = [:]

        for rawLine in body.split(whereSeparator: \.isNewline) {
            let line = rawLine.hasSuffix("\r") ? String(rawLine.dropLast()) : String(rawLine)
            guard let eq = line.firstIndex(of: "=") else { continue }
            let key = String(line[..<eq]).trimmingCharacters(in: .whitespaces)
            let value = String(line[line.index(after: eq)...])
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard !value.isEmpty,
                  !value.contains("\0"),
                  !value.contains("\r"),
                  !value.contains("\n") else { continue }
            if key == "PATH" {
                resolvedPath = value
            } else if allowedProxyKeys.contains(key) {
                proxyEnv[key] = value
            }
        }
        return Snapshot(path: resolvedPath, proxyEnvironment: proxyEnv)
    }

    /// 在后台线程同步运行；调用方负责不占用主线程。
    nonisolated static func probe() -> String? {
        probeSnapshot().path
    }

    /// 以 `0o600` 原子权限创建仅当前用户可读写的探测临时文件，杜绝含代理凭据的输出暴露给同机其他用户。
    nonisolated static func createPrivateProbeFile(
        in directory: URL = FileManager.default.temporaryDirectory
    ) -> (url: URL, handle: FileHandle)? {
        let url = directory.appendingPathComponent("hortus-login-env-\(UUID().uuidString)")
        let fd = Darwin.open(url.path, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, mode_t(0o600))
        guard fd >= 0 else { return nil }
        _ = Darwin.fchmod(fd, mode_t(0o600))
        return (url, FileHandle(fileDescriptor: fd, closeOnDealloc: true))
    }

    /// 在后台线程同步运行单次 `$SHELL -lc` 探测 PATH 与代理环境变量。
    nonisolated static func probeSnapshot() -> Snapshot {
        #if DEBUG
        if case let .path(path) = injectedPath(arguments: ProcessInfo.processInfo.arguments) {
            return Snapshot(path: path, proxyEnvironment: [:])
        }
        #endif
        let environment = ProcessInfo.processInfo.environment
        let shell = environment["SHELL"].flatMap { $0.isEmpty ? nil : $0 } ?? "/bin/zsh"
        guard FileManager.default.isExecutableFile(atPath: shell) else { return .empty }

        // 输出走仅当前用户可读写的 `0o600` 临时文件而不是管道：profile 留下的后台进程即使继承 stdout，
        // 也不会让读取端一直等到 EOF。
        guard let probeFile = createPrivateProbeFile() else { return .empty }
        let output = probeFile.url
        let handle = probeFile.handle
        defer { try? FileManager.default.removeItem(at: output) }

        let process = Process()
        process.executableURL = URL(fileURLWithPath: shell)
        process.arguments = ["-lc", probeCommand]
        process.environment = environment
        process.standardOutput = handle
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
        } catch {
            try? handle.close()
            return .empty
        }

        let deadline = Date().addingTimeInterval(1.5)
        while process.isRunning, Date() < deadline {
            Thread.sleep(forTimeInterval: 0.01)
        }
        if process.isRunning {
            process.terminate()
            let grace = Date().addingTimeInterval(0.2)
            while process.isRunning, Date() < grace {
                Thread.sleep(forTimeInterval: 0.01)
            }
            if process.isRunning {
                kill(process.processIdentifier, SIGKILL)
            }
        }
        process.waitUntilExit()
        try? handle.close()
        guard process.terminationStatus == 0,
              let data = try? Data(contentsOf: output) else { return .empty }
        let tail = data.suffix(64 * 1024)
        let text = String(decoding: tail, as: UTF8.self)
        return parseProbeOutput(text)
    }
}
