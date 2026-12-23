import CryptoKit
import Foundation
import LilCodeClient

/// One owner serializes persisted window edits away from AppKit. Callers
/// finish their debounce work before awaiting flush on quit or install.
package actor DraftStore {
    package enum Failure: Error, Equatable {
        case invalidInput, unsafeStorage, corrupt, tooLarge, unavailable
    }

    package static var defaultDirectory: URL {
        LocalInstallation.current.drafts
    }

    private let directory: URL
    private var pending: [DraftScope: [Change]] = [:]
    private var expected: [DraftScope: Data] = [:]

    package init(directory: URL = DraftStore.defaultDirectory) {
        self.directory = directory
    }

    /// A writer cannot switch grants or choose another destination at save time.
    nonisolated func writer(for scope: DraftScope) -> DraftWriter {
        DraftWriter(
            save: { try await self.save($0, for: scope) },
            flush: { try await self.flush() })
    }

    package func load(_ scope: DraftScope) throws -> [SavedWindow] {
        try validate(scope)
        if pending[scope] != nil { try commit(scope) }
        let snapshot = try withFolder { folder in try read(scope, in: folder) }
        expected[scope] = snapshot.digest
        return snapshot.windows.map(\.forRecovery)
    }

    package func save(_ window: SavedWindow, for scope: DraftScope) throws {
        try validate(scope, [window])
        try stage(id: window.id, value: window.forRecovery, for: scope)
    }

    /// Make room for an explicitly transferred draft or a new conversation.
    /// Persist any displaced input alongside its replacement in one write.
    func adopt(_ draft: SavedDraft, replacing previous: SavedWindow, for scope: DraftScope) throws -> UUID? {
        var windows = try load(scope)
        let index = windows.firstIndex { $0.id == previous.id }
        guard (index.map { windows[$0] } ?? SavedWindow(id: previous.id)) == previous else {
            throw Failure.unavailable
        }
        var replacement = previous
        replacement.selected = nil
        replacement.fresh = draft
        if let index { windows[index] = replacement } else { windows.append(replacement) }
        let displaced = SavedWindow(fresh: previous.fresh).reopeningDraft
        if let displaced { windows.append(displaced) }
        try save(windows, for: scope)
        try flush()
        return displaced?.id
    }

    /// Replace this scope's complete list, retaining the caller's window order.
    package func save(_ windows: [SavedWindow], for scope: DraftScope) throws {
        try validate(scope, windows)
        pending[scope] = [.replace(windows.map(\.forRecovery))]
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
            let archive = Archive(version: Archive.currentVersion, scope: scope, windows: windows)
            let payload = try JSONEncoder().encode(archive)
            guard payload.count <= DraftFolder.limit - SHA256.byteCount else { throw Failure.tooLarge }
            let digest = Data(SHA256.hash(data: payload))
            try folder.replace(name(for: scope), bytes: digest + payload)
            return digest
        }
        expected[scope] = digest
        pending[scope] = nil
    }

    private struct Archive: Codable {
        static let currentVersion = 2
        let version: Int
        let scope: DraftScope
        let windows: [SavedWindow]
    }

    private func name(for scope: DraftScope) -> String {
        // An incompatible archive must neither restore permissions nor be overwritten.
        let identity = "\(Archive.currentVersion):\(scope.identity)"
        return SHA256.hash(data: Data(identity.utf8)).map { String(format: "%02x", $0) }.joined() + ".drafts"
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
            archive.version == Archive.currentVersion, archive.scope == scope,
            (try? validate(scope, archive.windows)) != nil
        else { throw Failure.corrupt }
        return (archive.windows, digest)
    }

    private func validate(_ scope: DraftScope, _ windows: [SavedWindow] = []) throws {
        func present(_ id: String) -> Bool { !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        func valid(_ draft: SavedDraft, followUp: Bool) -> Bool {
            if let model = draft.requestModel {
                guard !followUp, draft.requestID != nil, LocalSelection.isOpenCodeModel(model) else {
                    return false
                }
            }
            guard scope.projectID != nil || (draft.access == .none && draft.location == .local) else {
                return false
            }
            guard let requestID = draft.requestID else { return draft.expectedHeadTurnID == nil }
            guard present(requestID) else { return false }
            return followUp ? draft.expectedHeadTurnID.map(present) == true : draft.expectedHeadTurnID == nil
        }
        guard [scope.deviceID, scope.clientID, scope.accountID].allSatisfy(present),
            scope.projectID.map(present) ?? true,
            scope.projectBinding.map({ scope.projectID != nil && present($0) }) ?? true,
            Set(windows.map(\.id)).count == windows.count
        else { throw Failure.invalidInput }
        for window in windows {
            guard window.selected.map(present) ?? true, window.threads.keys.allSatisfy(present),
                valid(window.fresh, followUp: false),
                window.threads.values.allSatisfy({ valid($0, followUp: true) })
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
