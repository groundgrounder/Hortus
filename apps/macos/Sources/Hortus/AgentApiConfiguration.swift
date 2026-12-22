import Foundation
import HortusCore

protocol AgentApiRuntimeFactory: Sendable {
    func makeRuntime() throws -> ApiAgentRuntimeHandle
}

struct ProductionAgentApiRuntimeFactory: AgentApiRuntimeFactory {
    func makeRuntime() -> ApiAgentRuntimeHandle { ApiAgentRuntimeHandle() }
}

extension ApiProviderFormat {
    var adapterID: String { self == .anthropic ? "anthropic" : "openai" }

    @MainActor var displayName: String {
        switch self {
        case .openAi: L10n.string("OpenAI Compatible")
        case .anthropic: "Anthropic"
        }
    }
}

enum AgentApiConfiguration {
    static let presets = HortusCore.apiProviderPresets()

    static func preset(for baseURL: String) -> ApiProviderPresetInfo? {
        let address = normalizedAddress(baseURL)
        return presets.first { normalizedAddress($0.baseUrl) == address }
    }

    private static func normalizedAddress(_ raw: String) -> String {
        let input = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var url = URLComponents(string: input) else { return input }
        url.scheme = url.scheme?.lowercased()
        url.host = url.host?.lowercased()
        while url.percentEncodedPath.hasSuffix("/") { url.percentEncodedPath.removeLast() }
        return url.string ?? input
    }

    static func validBaseURL(_ raw: String) -> String? {
        let input = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.contains(where: \.isWhitespace),
              let url = URLComponents(string: input), let scheme = url.scheme?.lowercased(),
              ["http", "https"].contains(scheme), let host = url.host, !host.isEmpty,
              url.user == nil, url.password == nil, url.query == nil, url.fragment == nil else { return nil }
        return input
    }

    static func allowsEmptyKey(_ address: String) -> Bool {
        if preset(for: address)?.isLocal == true { return true }
        guard let host = URLComponents(string: address)?.host?.lowercased() else { return false }
        return host == "localhost" || host == "127.0.0.1" || host == "[::1]" || host == "::1"
    }

    static func connection(for profile: ApiAgentProfileInfo, key: String?) throws -> ApiConnectionConfigInfo {
        guard let baseURL = validBaseURL(profile.baseUrl) else {
            throw CoreError.Failure(kind: "agent.invalid_config")
        }
        let apiKey = key?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !apiKey.isEmpty || allowsEmptyKey(baseURL) else {
            throw CoreError.Failure(kind: "agent.api_key_missing")
        }
        let proxy = profile.proxyMode ?? .follow
        let proxyURL = proxy == .forceProxy
            ? AgentProtocolBridge.validateProxyURL(profile.proxyUrl ?? "") : nil
        guard proxy != .forceProxy || proxyURL != nil else {
            throw CoreError.Failure(kind: "agent.proxy_url_missing")
        }
        // The Rust Follow policy reads system settings and bypass rules on macOS.
        return ApiConnectionConfigInfo(format: profile.format, baseUrl: baseURL, apiKey: apiKey,
            proxyMode: proxy, proxyUrl: proxyURL, connectTimeoutMs: nil, firstByteTimeoutMs: nil,
            idleTimeoutMs: nil)
    }

    @MainActor static func errorMessage(_ error: Error) -> String {
        if error is AgentApiSecretError {
            return L10n.string("Could not access the API key in Keychain.")
        }
        if let kind = AgentProtocolBridge.errorKind(of: error) {
            return errorMessage(kind)
        }
        return L10n.string("Could not connect to the Agent service. Check your network or proxy settings.")
    }

    @MainActor static func errorMessage(_ kind: String) -> String {
        switch kind {
        case "agent.api_key_missing":
            return L10n.string("Enter an API key in Agent settings.")
        case "agent.auth_required":
            return L10n.string("Authentication failed. Check the API key and try again.")
        case "agent.rate_limited":
            return L10n.string("The service is limiting requests. Try again later.")
        case "agent.tools_unsupported":
            return L10n.string("This model does not support tool calls. Choose another model in Agent settings.")
        case "agent.step_limit":
            return L10n.string("Reached the tool step limit before finishing. Increase Max Steps in Agent settings if needed.")
        case "agent.cancelled":
            return L10n.string("Request cancelled.")
        case "agent.closed":
            return L10n.string("The Agent session is closed. Start a new session to continue.")
        default:
            return AgentProtocolBridge.localizeErrorKey(kind)
        }
    }
}
