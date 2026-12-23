import Foundation
import Security
import Synchronization

/// Locally signed previews keep their profile when the executable changes.
/// A new build may need permission for several distinct login Keychain items.
/// Background work must never open an authentication dialog.
final class PreviewCredentials: ServiceCredentialsStore {
    private enum Request: Equatable, Sendable {
        case read(String)
        case insert(String)
        case replace(String)
    }

    private struct State {
        var blocked: Request?
        // Only values the user explicitly allowed for this running copy.
        var approved = [String: Data]()
    }

    private final class Approval: Sendable {
        let owner: ObjectIdentifier
        let request: Request
        let consumed = Mutex(false)

        init(_ store: PreviewCredentials, _ request: Request) {
            owner = ObjectIdentifier(store)
            self.request = request
        }
    }

    @TaskLocal private static var approval: Approval?
    // The legacy login Keychain interaction setting is process-wide. Include
    // interactive calls in the same critical section as silent ones.
    private static let accessLock = NSLock()
    private let state = Mutex(State())
    private let silent: any ServiceCredentialsStore
    private let interactive: any ServiceCredentialsStore

    init(
        silent: any ServiceCredentialsStore = QuietLoginKeychain(),
        interactive: any ServiceCredentialsStore = KeychainServiceCredentials(loginOnly: true)
    ) {
        self.silent = silent
        self.interactive = interactive
    }

    var needsApproval: Bool { state.withLock { $0.blocked != nil } }

    /// Only child tasks of this click can use the permission, once, for
    /// the exact operation that failed. A refresh in another window cannot.
    func withApproval<T>(_ action: () throws -> T) rethrows -> T {
        guard let blocked = state.withLock({ $0.blocked }) else { return try action() }
        return try Self.$approval.withValue(Approval(self, blocked), operation: action)
    }

    func load(key: String) throws -> Data? {
        try access(.read(key)) { store, permitted in
            if let saved = state.withLock({ $0.approved[key] }) { return saved }
            let value = try store.load(key: key)
            if permitted, let value { state.withLock { $0.approved[key] = value } }
            return value
        }
    }

    func insert(_ data: Data, key: String) throws -> Bool {
        try access(.insert(key)) { store, _ in try store.insert(data, key: key) }
    }

    func replace(_ data: Data, key: String) throws {
        try access(.replace(key)) { store, permitted in
            try store.replace(data, key: key)
            state.withLock { if permitted || $0.approved[key] != nil { $0.approved[key] = data } }
        }
    }

    private func access<T>(
        _ request: Request, _ perform: (any ServiceCredentialsStore, Bool) throws -> T
    ) throws -> T {
        try Task.checkCancellation()
        Self.accessLock.lock()
        defer { Self.accessLock.unlock() }
        try Task.checkCancellation()
        let permit = Self.approval
        let permitted =
            permit?.owner == ObjectIdentifier(self) && permit?.request == request
            && permit?.consumed.withLock { used in
                defer { used = true }
                return !used
            } == true
        if !permitted, state.withLock({ $0.blocked == request }) {
            throw ServiceFailure.credentials
        }
        do {
            let value = try perform(permitted ? interactive : silent, permitted)
            state.withLock { if $0.blocked == request { $0.blocked = nil } }
            return value
        } catch {
            state.withLock { $0.blocked = request }
            throw error
        }
    }
}

// Ad hoc builds use the file-based login Keychain. LAContext alone only
// suppresses UI for the data protection Keychain. The legacy setting is
// process-wide, so serialize calls and restore it before returning or throwing.
private struct QuietLoginKeychain: ServiceCredentialsStore {
    private let keychain = KeychainServiceCredentials(loginOnly: true)

    func load(key: String) throws -> Data? {
        try Self.withoutInteraction { try keychain.load(key: key) }
    }

    func insert(_ data: Data, key: String) throws -> Bool {
        try Self.withoutInteraction { try keychain.insert(data, key: key) }
    }

    func replace(_ data: Data, key: String) throws {
        try Self.withoutInteraction { try keychain.replace(data, key: key) }
    }

    private static func withoutInteraction<T>(_ operation: () throws -> T) throws -> T {
        var allowed = DarwinBoolean(false)
        guard SecKeychainGetUserInteractionAllowed(&allowed) == errSecSuccess else {
            throw ServiceFailure.credentials
        }
        guard allowed.boolValue else { return try operation() }
        guard SecKeychainSetUserInteractionAllowed(false) == errSecSuccess else {
            throw ServiceFailure.credentials
        }
        let result = Result(catching: operation)
        guard SecKeychainSetUserInteractionAllowed(true) == errSecSuccess else {
            throw ServiceFailure.credentials
        }
        return try result.get()
    }
}
