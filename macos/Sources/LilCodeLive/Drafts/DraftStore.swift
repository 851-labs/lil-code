import CryptoKit
import Foundation

/// One owner serializes persisted window edits away from AppKit. Callers
/// finish their debounce work before awaiting flush on quit or install.
package actor DraftStore {
    package enum Failure: Error, Equatable {
        case invalidInput, unsafeStorage, corrupt, tooLarge, unavailable
    }

    package static var defaultDirectory: URL {
        URL.applicationSupportDirectory.appending(path: "Lil Code/Drafts", directoryHint: .isDirectory)
    }

    private let directory: URL
    private var pending: [DraftScope: [Change]] = [:]
    private var expected: [DraftScope: Data] = [:]

    package init(directory: URL = DraftStore.defaultDirectory) {
        self.directory = directory
    }

    package func load(_ scope: DraftScope) throws -> [SavedWindow] {
        try validate(scope)
        if pending[scope] != nil { try commit(scope) }
        let snapshot = try withFolder { folder in try read(scope, in: folder) }
        expected[scope] = snapshot.digest
        return snapshot.windows
    }

    package func save(_ window: SavedWindow, for scope: DraftScope) throws {
        try validate(scope, [window])
        try stage(id: window.id, value: window, for: scope)
    }

    /// Replace this scope's complete list, retaining the caller's window order.
    package func save(_ windows: [SavedWindow], for scope: DraftScope) throws {
        try validate(scope, windows)
        pending[scope] = [.replace(windows)]
        try commit(scope)
    }

    package func remove(_ id: UUID, for scope: DraftScope) throws {
        try validate(scope)
        try stage(id: id, value: nil, for: scope)
    }

    /// Retry failed writes, then verify each saved archive before returning.
    /// Preparation and the final install check can call this independently.
    package func flush() throws {
        for scope in Array(pending.keys) { try commit(scope) }
        guard !expected.isEmpty else { return }
        try withFolder { folder in
            for (scope, digest) in expected {
                guard try read(scope, in: folder).digest == digest else { throw Failure.unavailable }
            }
            try folder.synchronize()
        }
    }

    private enum Change {
        case replace([SavedWindow])
        case edit(UUID, SavedWindow?)
    }

    private func stage(id: UUID, value: SavedWindow?, for scope: DraftScope) throws {
        // Bound the queue to the latest outstanding edit for each window,
        // even if a read-only volume stays unavailable through many edits.
        pending[scope, default: []].removeAll {
            if case .edit(let previous, _) = $0 { return previous == id }
            return false
        }
        pending[scope, default: []].append(.edit(id, value))
        try commit(scope)
    }

    private func commit(_ scope: DraftScope) throws {
        guard let changes = pending[scope] else { return }
        let digest = try withFolder { folder in
            // Even a full replacement must not silently overwrite a corrupt,
            // redirected or wrong-scope archive.
            var windows = try read(scope, in: folder).windows
            for change in changes {
                switch change {
                case .replace(let list): windows = list
                case .edit(let id, let value):
                    if let index = windows.firstIndex(where: { $0.id == id }) {
                        if let value { windows[index] = value } else { windows.remove(at: index) }
                    } else if let value {
                        windows.append(value)
                    }
                }
            }
            let payload = try JSONEncoder().encode(Archive(version: 1, scope: scope, windows: windows))
            guard payload.count <= DraftFolder.limit - SHA256.byteCount else { throw Failure.tooLarge }
            let digest = Data(SHA256.hash(data: payload))
            try folder.replace(name(for: scope), bytes: digest + payload)
            return digest
        }
        expected[scope] = digest
        pending[scope] = nil
    }

    private struct Archive: Codable {
        let version: Int
        let scope: DraftScope
        let windows: [SavedWindow]
    }

    private func name(for scope: DraftScope) -> String {
        SHA256.hash(data: Data(scope.identity.utf8)).map { String(format: "%02x", $0) }.joined() + ".drafts"
    }

    private func read(_ scope: DraftScope, in folder: DraftFolder) throws -> (
        windows: [SavedWindow], digest: Data?
    ) {
        guard let bytes = try folder.read(name(for: scope)) else {
            guard expected[scope] == nil else { throw Failure.unavailable }
            return ([], nil)
        }
        let payload = bytes.dropFirst(SHA256.byteCount)
        let digest = Data(SHA256.hash(data: payload))
        guard bytes.prefix(SHA256.byteCount).elementsEqual(digest),
            let archive = try? JSONDecoder().decode(Archive.self, from: payload),
            archive.version == 1, archive.scope == scope,
            (try? validate(scope, archive.windows)) != nil
        else { throw Failure.corrupt }
        return (archive.windows, digest)
    }

    private func validate(_ scope: DraftScope, _ windows: [SavedWindow] = []) throws {
        func present(_ id: String) -> Bool { !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        guard [scope.deviceID, scope.clientID, scope.projectID].allSatisfy(present),
            scope.accountID.map(present) ?? true, Set(windows.map(\.id)).count == windows.count
        else { throw Failure.invalidInput }
        for window in windows {
            guard window.selected.map(present) ?? true, window.threads.keys.allSatisfy(present),
                window.fresh.requestID.map(present) ?? true,
                window.threads.values.allSatisfy({ $0.requestID.map(present) ?? true })
            else { throw Failure.invalidInput }
        }
    }

    private func withFolder<T>(_ work: (DraftFolder) throws -> T) throws -> T {
        do {
            return try work(DraftFolder(directory))
        } catch let error as Failure {
            throw error
        } catch {
            // Filesystem and decoder diagnostics can include private paths or contents.
            throw Failure.unavailable
        }
    }
}
