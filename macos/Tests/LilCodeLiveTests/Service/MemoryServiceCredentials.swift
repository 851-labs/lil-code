import Foundation
import Synchronization

@testable import LilCodeLive

/// Tests never access the Mac user's Keychain.
final class MemoryServiceCredentials: ServiceCredentialsStore {
    private let values = Mutex([String: Data]())

    func load(key: String) -> Data? {
        values.withLock { $0[key] }
    }

    func insert(_ data: Data, key: String) -> Bool {
        values.withLock { entries in
            guard entries[key] == nil else { return false }
            entries[key] = data
            return true
        }
    }

    func replace(_ data: Data, key: String) throws {
        try values.withLock { entries in
            guard entries[key] != nil else { throw ServiceFailure.credentials }
            entries[key] = data
        }
    }
}
