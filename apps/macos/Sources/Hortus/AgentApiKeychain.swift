import Foundation
import Security
import Synchronization

protocol AgentApiSecretStore: Sendable {
    func readKey(profileID: String) throws -> String?
    func saveKey(_ key: String, profileID: String) throws
    func deleteKey(profileID: String) throws
    func hasKey(profileID: String) -> Bool
}

extension AgentApiSecretStore {
    func hasKey(profileID: String) -> Bool {
        (try? readKey(profileID: profileID)) != nil
    }
}

enum AgentApiSecretError: Error {
    case unavailable
}

struct KeychainAgentApiSecretStore: AgentApiSecretStore {
    private static let service = "io.github.groundgrounder.Hortus.agent-api"

    private func query(_ profileID: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.service,
            kSecAttrAccount as String: profileID,
        ]
    }

    func hasKey(profileID: String) -> Bool {
        var attributes = query(profileID)
        attributes[kSecReturnAttributes as String] = true
        attributes[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        return SecItemCopyMatching(attributes as CFDictionary, &result) == errSecSuccess
    }

    func readKey(profileID: String) throws -> String? {
        var attributes = query(profileID)
        attributes[kSecReturnData as String] = true
        attributes[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(attributes as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = result as? Data,
              let key = String(data: data, encoding: .utf8) else {
            throw AgentApiSecretError.unavailable
        }
        return key
    }

    func saveKey(_ key: String, profileID: String) throws {
        let query = query(profileID)
        let changes = [kSecValueData as String: Data(key.utf8)]
        var status = SecItemUpdate(query as CFDictionary, changes as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query.merging(changes as [String: Any]) { _, new in new } as CFDictionary, nil)
            if status == errSecDuplicateItem {
                status = SecItemUpdate(query as CFDictionary, changes as CFDictionary)
            }
        }
        guard status == errSecSuccess else { throw AgentApiSecretError.unavailable }
    }

    func deleteKey(profileID: String) throws {
        let status = SecItemDelete(query(profileID) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw AgentApiSecretError.unavailable
        }
    }
}

final class InMemoryAgentApiSecretStore: AgentApiSecretStore {
    private let keys = Mutex<[String: String]>([:])

    func readKey(profileID: String) -> String? {
        keys.withLock { $0[profileID] }
    }

    func saveKey(_ key: String, profileID: String) {
        keys.withLock { $0[profileID] = key }
    }

    func deleteKey(profileID: String) {
        keys.withLock { $0[profileID] = nil }
    }
}
