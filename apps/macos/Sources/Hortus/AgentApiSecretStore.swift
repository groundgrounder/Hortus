import Darwin
import Foundation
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

final class FileAgentApiSecretStore: AgentApiSecretStore {
    private static let schemaVersion = 1
    private static let maxFileBytes = 1024 * 1024
    private static let directoryMode: mode_t = 0o700
    private static let fileMode: mode_t = 0o600

    private struct Payload: Codable {
        let version: Int
        let keys: [String: String]
    }

    private struct FileStamp: Equatable {
        let dev: dev_t
        let ino: ino_t
        let size: off_t
        let mtimeSec: Int
        let mtimeNsec: Int

        init(_ st: stat) {
            dev = st.st_dev
            ino = st.st_ino
            size = st.st_size
            mtimeSec = st.st_mtimespec.tv_sec
            mtimeNsec = st.st_mtimespec.tv_nsec
        }
    }

    private struct State {
        var loaded = false
        var stamp: FileStamp?
        var keys: [String: String] = [:]
    }

    static let shared = FileAgentApiSecretStore()
    let fileURL: URL
    private let state = Mutex(State())

    init(fileURL: URL = defaultFileURL()) {
        self.fileURL = fileURL
    }

    static func defaultFileURL() -> URL {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Library/Application Support", isDirectory: true)
        return support
            .appendingPathComponent("Hortus", isDirectory: true)
            .appendingPathComponent("api-keys.json", isDirectory: false)
    }

    func hasKey(profileID: String) -> Bool {
        (try? readKey(profileID: profileID)) != nil
    }

    func readKey(profileID: String) throws -> String? {
        try state.withLock { state in
            try ensureKeysLoadedLocked(&state)
            return state.keys[profileID]
        }
    }

    func saveKey(_ key: String, profileID: String) throws {
        try state.withLock { state in
            let parentURL = try ensureParentDirectoryLocked()
            _ = try validateTargetNotSpecialLocked()
            try ensureKeysLoadedLocked(&state)
            var updated = state.keys
            updated[profileID] = key
            let newStamp = try writeAtomicallyLocked(updated, in: parentURL)
            state.keys = updated
            state.stamp = newStamp
            state.loaded = true
        }
    }

    func deleteKey(profileID: String) throws {
        try state.withLock { state in
            let parentPath = fileURL.deletingLastPathComponent().path
            var parentStat = stat()
            if lstat(parentPath, &parentStat) != 0 {
                if errno == ENOENT {
                    state.keys = [:]
                    state.stamp = nil
                    state.loaded = true
                    return
                }
                throw AgentApiSecretError.unavailable
            }
            guard (parentStat.st_mode & S_IFMT) == S_IFDIR else {
                throw AgentApiSecretError.unavailable
            }
            guard try validateTargetNotSpecialLocked() else {
                state.keys = [:]
                state.stamp = nil
                state.loaded = true
                return
            }
            try ensureKeysLoadedLocked(&state)
            guard state.keys[profileID] != nil else { return }
            var updated = state.keys
            updated.removeValue(forKey: profileID)
            let parentURL = try ensureParentDirectoryLocked()
            let newStamp = try writeAtomicallyLocked(updated, in: parentURL)
            state.keys = updated
            state.stamp = newStamp
            state.loaded = true
        }
    }

    private func ensureParentDirectoryLocked() throws -> URL {
        let parentURL = fileURL.deletingLastPathComponent()
        let parentPath = parentURL.path
        var st = stat()
        if lstat(parentPath, &st) != 0 {
            guard errno == ENOENT else { throw AgentApiSecretError.unavailable }
            do {
                try FileManager.default.createDirectory(
                    at: parentURL,
                    withIntermediateDirectories: true,
                    attributes: [.posixPermissions: Int(Self.directoryMode)]
                )
            } catch {
                throw AgentApiSecretError.unavailable
            }
            guard lstat(parentPath, &st) == 0 else {
                throw AgentApiSecretError.unavailable
            }
        }
        guard (st.st_mode & S_IFMT) == S_IFDIR else {
            throw AgentApiSecretError.unavailable
        }
        if (st.st_mode & 0o777) != Self.directoryMode {
            guard chmod(parentPath, Self.directoryMode) == 0 else {
                throw AgentApiSecretError.unavailable
            }
        }
        return parentURL
    }

    private func validateTargetNotSpecialLocked() throws -> Bool {
        var st = stat()
        if lstat(fileURL.path, &st) != 0 {
            if errno == ENOENT { return false }
            throw AgentApiSecretError.unavailable
        }
        guard (st.st_mode & S_IFMT) == S_IFREG else {
            throw AgentApiSecretError.unavailable
        }
        return true
    }

    private func ensureKeysLoadedLocked(_ state: inout State) throws {
        let parentPath = fileURL.deletingLastPathComponent().path
        var parentStat = stat()
        if lstat(parentPath, &parentStat) != 0 {
            if errno == ENOENT {
                state.keys = [:]
                state.stamp = nil
                state.loaded = true
                return
            }
            throw AgentApiSecretError.unavailable
        }
        guard (parentStat.st_mode & S_IFMT) == S_IFDIR else {
            throw AgentApiSecretError.unavailable
        }

        var st = stat()
        if lstat(fileURL.path, &st) != 0 {
            if errno == ENOENT {
                state.keys = [:]
                state.stamp = nil
                state.loaded = true
                return
            }
            throw AgentApiSecretError.unavailable
        }
        guard (st.st_mode & S_IFMT) == S_IFREG else {
            throw AgentApiSecretError.unavailable
        }

        let currentStamp = FileStamp(st)
        if state.loaded && state.stamp == currentStamp {
            return
        }

        let (data, openedStamp) = try readRegularFileLocked(at: fileURL.path)
        let payload = try decodePayload(from: data)
        state.keys = payload.keys
        state.stamp = openedStamp
        state.loaded = true
    }

    private func readRegularFileLocked(at path: String) throws -> (Data, FileStamp) {
        let fd = open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK)
        guard fd >= 0 else { throw AgentApiSecretError.unavailable }
        defer { _ = close(fd) }

        var st = stat()
        guard fstat(fd, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_size >= 0,
              st.st_size <= Self.maxFileBytes else {
            throw AgentApiSecretError.unavailable
        }

        var data = Data()
        data.reserveCapacity(Int(st.st_size))
        var buffer = [UInt8](repeating: 0, count: 8192)
        while true {
            let count = buffer.withUnsafeMutableBytes { raw in
                Darwin.read(fd, raw.baseAddress, raw.count)
            }
            if count == 0 { break }
            if count < 0 {
                if errno == EINTR { continue }
                throw AgentApiSecretError.unavailable
            }
            guard data.count + count <= Self.maxFileBytes else {
                throw AgentApiSecretError.unavailable
            }
            data.append(contentsOf: buffer.prefix(count))
        }
        return (data, FileStamp(st))
    }

    private func decodePayload(from data: Data) throws -> Payload {
        do {
            let payload = try JSONDecoder().decode(Payload.self, from: data)
            guard payload.version == Self.schemaVersion else {
                throw AgentApiSecretError.unavailable
            }
            return payload
        } catch {
            throw AgentApiSecretError.unavailable
        }
    }

    private func writeAtomicallyLocked(_ keys: [String: String], in parentURL: URL) throws -> FileStamp {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let data: Data
        do {
            data = try encoder.encode(Payload(version: Self.schemaVersion, keys: keys))
        } catch {
            throw AgentApiSecretError.unavailable
        }
        guard data.count <= Self.maxFileBytes else {
            throw AgentApiSecretError.unavailable
        }

        let tempURL = parentURL.appendingPathComponent(".api-keys.\(UUID().uuidString).tmp", isDirectory: false)
        let tempPath = tempURL.path
        let fd = open(tempPath, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, Self.fileMode)
        guard fd >= 0 else { throw AgentApiSecretError.unavailable }

        var unlinked = false
        func cleanupTemp() {
            if !unlinked {
                _ = unlink(tempPath)
                unlinked = true
            }
        }

        let stamp: FileStamp
        do {
            guard fchmod(fd, Self.fileMode) == 0 else {
                throw AgentApiSecretError.unavailable
            }
            try data.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return }
                var offset = 0
                while offset < raw.count {
                    let written = Darwin.write(fd, base.advanced(by: offset), raw.count - offset)
                    if written < 0 {
                        if errno == EINTR { continue }
                        throw AgentApiSecretError.unavailable
                    }
                    guard written > 0 else { throw AgentApiSecretError.unavailable }
                    offset += written
                }
            }
            guard fsync(fd) == 0 else {
                throw AgentApiSecretError.unavailable
            }
            var st = stat()
            guard fstat(fd, &st) == 0 else {
                throw AgentApiSecretError.unavailable
            }
            stamp = FileStamp(st)
        } catch {
            _ = close(fd)
            cleanupTemp()
            throw AgentApiSecretError.unavailable
        }

        guard close(fd) == 0 else {
            cleanupTemp()
            throw AgentApiSecretError.unavailable
        }

        var parentStat = stat()
        guard lstat(parentURL.path, &parentStat) == 0,
              (parentStat.st_mode & S_IFMT) == S_IFDIR else {
            cleanupTemp()
            throw AgentApiSecretError.unavailable
        }
        do {
            _ = try validateTargetNotSpecialLocked()
        } catch {
            cleanupTemp()
            throw AgentApiSecretError.unavailable
        }

        guard rename(tempPath, fileURL.path) == 0 else {
            cleanupTemp()
            throw AgentApiSecretError.unavailable
        }
        unlinked = true
        var excludedURL = fileURL
        var resourceValues = URLResourceValues()
        resourceValues.isExcludedFromBackup = true
        try? excludedURL.setResourceValues(resourceValues)

        let dirFD = open(parentURL.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        if dirFD >= 0 {
            _ = fsync(dirFD)
            _ = close(dirFD)
        }
        return stamp
    }
}

#if DEBUG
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
#endif
