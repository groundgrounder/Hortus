import Foundation
import HortusApple
import HortusCore

/// 公开官方协议 Agent 快捷预设（添加独立配置档，绝不覆盖当前编辑项）。
enum AgentProtocolPreset: String, CaseIterable, Identifiable, Hashable, Sendable {
    case antigravity
    case omp
    case codex

    var id: String { rawValue }

    var profileBaseID: String {
        switch self {
        case .antigravity: "agy"
        case .omp: "omp"
        case .codex: "codex"
        }
    }

    var displayName: String {
        switch self {
        case .antigravity: "Antigravity CLI"
        case .omp: "OMP"
        case .codex: "Codex"
        }
    }

    var adapter: String {
        switch self {
        case .antigravity, .omp: "acp"
        case .codex: "codex"
        }
    }

    var protocolTag: String {
        switch self {
        case .antigravity, .omp: "ACP"
        case .codex: "Codex"
        }
    }

    var command: String {
        switch self {
        case .antigravity: "agy"
        case .omp: "omp"
        case .codex: "codex"
        }
    }

    var args: [String] {
        switch self {
        case .antigravity: ["acp", "--stdio"]
        case .omp: ["--mode=acp"]
        case .codex: ["app-server", "--stdio"]
        }
    }
}

/// 原生 Agent 运行时构造协议：生产环境创建真实子进程运行时，单测可注入离线确定性 Mock 运行时。
protocol AgentRuntimeFactory: Sendable {
    func makeRuntime() throws -> AgentRuntimeHandle
}

struct ProductionAgentRuntimeFactory: AgentRuntimeFactory {
    func makeRuntime() throws -> AgentRuntimeHandle {
        AgentRuntimeHandle()
    }
}

struct EnvParseError: Error, Equatable, Sendable {
    let line: Int
}

/// 结构化配置档识别、启动参数组装、环境变量与代理校验及错误本地化桥接层。
@MainActor
enum AgentProtocolBridge {
    nonisolated static func normalizedAdapter(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch trimmed {
        case "acp", "codex": return trimmed
        default: return nil
        }
    }

    nonisolated static func parseAdapter(_ raw: String?) -> AgentAdapterKind? {
        switch normalizedAdapter(raw) {
        case "acp": .acp
        case "codex": .codex
        default: nil
        }
    }

    nonisolated static func adapterName(_ adapter: AgentAdapterKind) -> String {
        switch adapter {
        case .acp: "acp"
        case .codex: "codex"
        }
    }

    nonisolated static func isStructuredAdapter(_ raw: String?) -> Bool {
        parseAdapter(raw) != nil
    }

    nonisolated static func isStructuredProfile(_ profile: StructuredAgentProfileInfo) -> Bool {
        parseAdapter(profile.adapter) != nil
    }

    nonisolated static func proxyMode(for raw: String?) -> AgentProxyMode {
        let normalized = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        switch normalized {
        case "force_direct", "direct": return .forceDirect
        case "force_proxy", "proxy": return .forceProxy
        default: return .follow
        }
    }

    nonisolated static func proxyModeKey(for raw: String?) -> String {
        switch proxyMode(for: raw) {
        case .follow: "follow"
        case .forceDirect: "force_direct"
        case .forceProxy: "force_proxy"
        }
    }

    nonisolated static func validateProxyURL(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.contains("\0"),
              !trimmed.contains("\r"),
              !trimmed.contains("\n"),
              !trimmed.contains(where: \.isWhitespace) else {
            return nil
        }
        return trimmed
    }

    nonisolated static func formatEnvOverrides(_ env: [String: String]) -> String {
        env.keys.sorted().map { key in "\(key)=\(env[key] ?? "")" }.joined(separator: "\n")
    }

    nonisolated static func formatEnvUnset(_ unset: [String]) -> String {
        unset.joined(separator: "\n")
    }

    /// 将参数数组格式化为单行可编辑字符串；含空白或引号的参数自动安全加引号。
    nonisolated static func formatArguments(_ args: [String]) -> String {
        args.map { arg in
            if arg.isEmpty {
                return "\"\""
            }
            let needsQuote = arg.contains { $0.isWhitespace || $0 == "\"" || $0 == "'" || $0 == "\\" }
            guard needsQuote else { return arg }
            let escaped = arg
                .replacingOccurrences(of: "\\", with: "\\\\")
                .replacingOccurrences(of: "\"", with: "\\\"")
            return "\"\(escaped)\""
        }
        .joined(separator: " ")
    }

    /// 解析单行参数字符串为参数数组（支持单引号、双引号与反斜杠转义，绝不调用子进程）。
    nonisolated static func parseArguments(_ raw: String) -> [String] {
        var result: [String] = []
        var current = ""
        var inSingle = false
        var inDouble = false
        var escaping = false
        var hasToken = false

        for ch in raw {
            if escaping {
                current.append(ch)
                escaping = false
                hasToken = true
                continue
            }
            if inSingle {
                if ch == "'" {
                    inSingle = false
                } else {
                    current.append(ch)
                }
                hasToken = true
                continue
            }
            if inDouble {
                if ch == "\"" {
                    inDouble = false
                } else if ch == "\\" {
                    escaping = true
                } else {
                    current.append(ch)
                }
                hasToken = true
                continue
            }
            if ch == "\\" {
                escaping = true
                hasToken = true
            } else if ch == "'" {
                inSingle = true
                hasToken = true
            } else if ch == "\"" {
                inDouble = true
                hasToken = true
            } else if ch.isWhitespace {
                if hasToken {
                    result.append(current)
                    current = ""
                    hasToken = false
                }
            } else {
                current.append(ch)
                hasToken = true
            }
        }
        if escaping {
            current.append("\\")
            hasToken = true
        }
        if hasToken {
            result.append(current)
        }
        return result
    }

    /// 逐行解析 `KEY=VALUE` 环境变量覆盖；返回失败的 1-based 行号。
    nonisolated static func parseEnvOverrides(_ raw: String) -> Result<[String: String], EnvParseError> {
        var map: [String: String] = [:]
        let lines = raw.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
        for (index, rawLine) in lines.enumerated() {
            let line = rawLine.hasSuffix("\r") ? String(rawLine.dropLast()) : String(rawLine)
            if line.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                continue
            }
            guard let eq = line.firstIndex(of: "=") else {
                return .failure(EnvParseError(line: index + 1))
            }
            let key = String(line[..<eq]).trimmingCharacters(in: .whitespaces)
            let value = String(line[line.index(after: eq)...])
            if key.isEmpty
                || key.contains("\0") || key.contains("\r") || key.contains("\n")
                || key.contains(where: \.isWhitespace)
                || value.contains("\0") || value.contains("\r") || value.contains("\n") {
                return .failure(EnvParseError(line: index + 1))
            }
            map[key] = value
        }
        return .success(map)
    }

    /// 逐行解析要移除的环境变量名；去重保序，返回失败的 1-based 行号。
    nonisolated static func parseEnvUnset(_ raw: String) -> Result<[String], EnvParseError> {
        var result: [String] = []
        let lines = raw.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
        for (index, rawLine) in lines.enumerated() {
            let key = String(rawLine).trimmingCharacters(in: .whitespacesAndNewlines)
            if key.isEmpty { continue }
            if key.contains("=") || key.contains("\0") || key.contains("\r") || key.contains("\n")
                || key.contains(where: \.isWhitespace) {
                return .failure(EnvParseError(line: index + 1))
            }
            if !result.contains(key) {
                result.append(key)
            }
        }
        return .success(result)
    }

    /// 组装 `AgentSessionStartConfig`：
    /// - 仅当用户未在 `profile.env` / `profile.envUnset` 显式配置 `PATH` 时注入 `effectivePath`；
    /// - 仅当磁盘存在真实可执行 `hortus` 时挂载内置 `hortus` stdio MCP，杜绝 `ENOENT`。
    nonisolated static func buildSessionStartConfig(
        profile: StructuredAgentProfileInfo,
        resolvedExecutable: String?,
        vaultRoot: String,
        effectivePath: String?,
        hortusCLIPath: String?,
        permissionMode: AgentPermissionMode
    ) throws -> AgentSessionStartConfig {
        guard let adapter = parseAdapter(profile.adapter) else {
            throw CoreError.Failure(kind: "agent.adapter_invalid")
        }
        let commandCandidate = resolvedExecutable?.trimmingCharacters(in: .whitespacesAndNewlines)
        let command = (commandCandidate?.isEmpty == false ? commandCandidate : nil)
            ?? profile.command.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !command.isEmpty else {
            throw CoreError.Failure(kind: "agent.command_empty")
        }

        let mode = proxyMode(for: profile.proxyMode)
        let validatedProxyURL: String?
        if mode == .forceProxy {
            guard let valid = validateProxyURL(profile.proxyUrl ?? "") else {
                throw CoreError.Failure(kind: "agent.proxy_url_missing")
            }
            validatedProxyURL = valid
        } else {
            validatedProxyURL = nil
        }

        var envSet = profile.env
        let envUnset = profile.envUnset
        let userSetPath = envSet.keys.contains("PATH")
        let userUnsetPath = envUnset.contains("PATH")
        if !userSetPath && !userUnsetPath,
           let effectivePath,
           !effectivePath.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            envSet["PATH"] = effectivePath
        }

        var mcp: [AgentMcpStdioSpec] = []
        if let rawCLI = hortusCLIPath?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawCLI.isEmpty,
           CLIHelper.isExecutableRegularFile(atPath: rawCLI) {
            mcp.append(AgentMcpStdioSpec(
                name: "hortus",
                command: rawCLI,
                args: ["mcp", "--vault", vaultRoot],
                env: [:]
            ))
        }

        return AgentSessionStartConfig(
            adapter: adapter,
            command: command,
            args: profile.args,
            cwd: vaultRoot,
            envSet: envSet,
            envUnset: envUnset,
            proxyMode: mode,
            proxyUrl: validatedProxyURL,
            permissionMode: permissionMode,
            mcp: mcp
        )
    }

    nonisolated static func errorKind(of error: Error) -> String? {
        guard let coreError = error as? CoreError else { return nil }
        switch coreError {
        case let .Failure(kind): return kind
        }
    }

    static func localizeErrorKey(_ key: String) -> String {
        switch key {
        case "agent.unsupported_read_only":
            return L10n.string("Read-only mode is not supported by this ACP engine. Switch permission mode instead.")
        case "agent.unsupported_capability":
            return L10n.string("This Agent does not support the requested capability.")
        case "agent.resume_unavailable":
            return L10n.string("This session could not be resumed. Start a new session instead.")
        case "agent.spawn_failed":
            return L10n.string("Could not start Agent command. Check the command path in Settings.")
        case "agent.timeout":
            return L10n.string("Agent request timed out.")
        case "agent.transport_closed":
            return L10n.string("Agent connection closed unexpectedly.")
        case "agent.turn_busy":
            return L10n.string("Wait for the current response to finish before continuing.")
        case "agent.approval_expired":
            return L10n.string("This approval request has already expired.")
        case "agent.adapter_invalid":
            return L10n.string("Unsupported protocol")
        case "agent.command_empty":
            return L10n.string("Enter an Agent command first.")
        case "agent.proxy_url_missing":
            return L10n.string("Custom proxy mode requires a valid proxy URL.")
        case "agent.invalid_config":
            return L10n.string("Invalid Agent profile configuration.")
        case "agent.protocol_error":
            return L10n.string("Agent protocol error.")
        case "history.incomplete_session":
            return L10n.string("This session snapshot is incomplete or missing and cannot be resumed.")
        case "history.session_not_bindable":
            return L10n.string("This session could not be bound.")
        case "history.invalid_transcript", "history.transcript_too_large":
            return L10n.string("Saved conversation transcript could not be read.")
        default:
            return L10n.macErrorKey(key)
        }
    }

    static func localizedThoughtLevelName(id: String, name: String) -> String {
        let key = id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch key {
        case "off", "none", "disabled":
            return L10n.string("Off")
        case "minimal":
            return L10n.string("Minimal")
        case "low":
            return L10n.string("Low")
        case "medium", "med":
            return L10n.string("Medium")
        case "high":
            return L10n.string("High")
        case "xhigh", "extra_high", "extra-high", "very_high", "very-high":
            return L10n.string("Extra High")
        case "max", "maximum":
            return L10n.string("Max")
        default:
            let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? id : trimmed
        }
    }

    static func localizeError(_ error: Error) -> String {
        if let kind = errorKind(of: error) {
            return localizeErrorKey(kind)
        }
        return L10n.macError(error)
    }

    /// 仅基于引擎真实回报字段格式化轮次页脚；缺失模型或用量时绝不杜撰。
    static func formatTurnMeta(model: String?, usage: AgentUsageInfo?, status: String) -> String {
        var parts: [String] = []
        if let rawModel = model?.trimmingCharacters(in: .whitespacesAndNewlines), !rawModel.isEmpty {
            parts.append(rawModel)
        }
        if let usage {
            if let input = usage.input, let output = usage.output {
                parts.append(L10n.string("%llu in · %llu out", input, output))
            } else if let total = usage.total {
                parts.append(L10n.string("%llu total", total))
            }
        }
        switch status {
        case "cancelled":
            parts.append(L10n.string("Stopped"))
        case "failed":
            parts.append(L10n.string("Failed"))
        default:
            break
        }
        return parts.joined(separator: " · ")
    }
}
