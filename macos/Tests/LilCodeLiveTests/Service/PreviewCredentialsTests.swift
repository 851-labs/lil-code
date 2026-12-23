import Foundation
import Synchronization
import Testing

@testable import LilCodeLive

struct PreviewCredentialsTests {
    private final class Store: ServiceCredentialsStore {
        private let log = Mutex([String]())
        var calls: [String] { log.withLock { $0 } }
        let result: Mutex<Result<Data?, ServiceFailure>>

        init(_ response: Result<Data?, ServiceFailure> = .failure(.credentials)) {
            result = Mutex(response)
        }

        @discardableResult private func attempt(_ call: String) throws -> Data? {
            log.withLock { $0.append(call) }
            return try result.withLock { try $0.get() }
        }

        func load(key: String) throws -> Data? { try attempt("read \(key)") }

        func insert(_ data: Data, key: String) throws -> Bool {
            try attempt("insert \(key)")
            return true
        }

        func replace(_ data: Data, key: String) throws { try attempt("replace \(key)") }
    }

    @Test func denialIsNotAbsenceAndCannotProvisionAnotherProfile() throws {
        let silent = Store()
        let prompt = Store()
        let credentials = PreviewCredentials(silent: silent, interactive: prompt)
        let url = URL.temporaryDirectory.appending(path: UUID().uuidString)
        let profile = ServiceProfile(url: url, store: credentials)

        #expect(throws: ServiceFailure.credentials) { try profile.load(allowCreation: true) }
        #expect(credentials.needsApproval)
        #expect(throws: ServiceFailure.credentials) { try profile.load(allowCreation: true) }
        #expect(silent.calls.count == 1 && silent.calls.first?.hasPrefix("read ") == true)
        #expect(prompt.calls.isEmpty)

        let empty = PreviewCredentials(silent: MemoryServiceCredentials(), interactive: prompt)
        #expect(try empty.load(key: "missing") == nil)
        #expect(!empty.needsApproval && prompt.calls.isEmpty)
    }

    @Test func approvalCannotBeUsedByAnotherTaskStoreKeyOrOperation() async {
        let prompt = Store(.success(Data([1])))
        let credentials = PreviewCredentials(silent: Store(), interactive: prompt)
        let other = PreviewCredentials(silent: Store(), interactive: prompt)
        #expect(throws: ServiceFailure.credentials) { try credentials.load(key: "device") }
        let click = credentials.withApproval {
            Task {
                let background = Task.detached { try credentials.load(key: "device") }
                await #expect(throws: ServiceFailure.credentials) { try await background.value }
                #expect(throws: ServiceFailure.credentials) { try other.load(key: "device") }
                #expect(throws: ServiceFailure.credentials) { try credentials.load(key: "grant") }
                #expect(throws: ServiceFailure.credentials) { try credentials.replace(Data([2]), key: "device") }
                #expect(throws: ServiceFailure.credentials) { try credentials.insert(Data([3]), key: "device") }
            }
        }
        await click.value
        #expect(prompt.calls.isEmpty)
    }

    @Test func aDeniedClickCannotPromptTwiceAndCanBeRetried() async throws {
        let prompt = Store()
        let credentials = PreviewCredentials(silent: Store(), interactive: prompt)
        #expect(throws: ServiceFailure.credentials) { try credentials.load(key: "pair") }
        let denied = credentials.withApproval {
            Task {
                for _ in 0..<2 {
                    #expect(throws: ServiceFailure.credentials) { try credentials.load(key: "pair") }
                }
            }
        }
        await denied.value
        #expect(credentials.needsApproval && prompt.calls == ["read pair"])

        prompt.result.withLock { $0 = .success(Data([1])) }
        let retry = credentials.withApproval {
            Task {
                let pair = try credentials.load(key: "pair")
                #expect(throws: ServiceFailure.credentials) { try credentials.load(key: "grant") }
                return pair
            }
        }
        #expect(try await retry.value == Data([1]))
        #expect(credentials.needsApproval && prompt.calls == ["read pair", "read pair"])
        let grant = credentials.withApproval { Task { try credentials.load(key: "grant") } }
        #expect(try await grant.value == Data([1]))
        #expect(!credentials.needsApproval && prompt.calls.last == "read grant")
    }

    @Test func cancelledRetryDoesNotPrompt() async {
        let prompt = Store(.success(Data([1])))
        let credentials = PreviewCredentials(silent: Store(), interactive: prompt)
        #expect(throws: ServiceFailure.credentials) { try credentials.load(key: "pair") }
        let cancelled = credentials.withApproval {
            Task {
                withUnsafeCurrentTask { $0?.cancel() }
                return try credentials.load(key: "pair")
            }
        }
        await #expect(throws: CancellationError.self) { try await cancelled.value }
        #expect(credentials.needsApproval && prompt.calls.isEmpty)
    }

    @Test func approvedValuesFollowReplacementsOnlyForThisSession() async throws {
        let prompt = Store(.success(Data([1])))
        let silent = Store()
        let credentials = PreviewCredentials(silent: silent, interactive: prompt)
        #expect(throws: ServiceFailure.credentials) { try credentials.load(key: "device") }
        let read = credentials.withApproval { Task { try credentials.load(key: "device") } }
        #expect(try await read.value == Data([1]))
        #expect(try credentials.load(key: "device") == Data([1]))

        let updated = Data([2])
        #expect(throws: ServiceFailure.credentials) { try credentials.replace(updated, key: "device") }
        #expect(try credentials.load(key: "device") == Data([1]))
        let replace = credentials.withApproval { Task { try credentials.replace(updated, key: "device") } }
        try await replace.value
        #expect(try credentials.load(key: "device") == updated)
        #expect(!credentials.needsApproval)
        let reopened = PreviewCredentials(silent: silent, interactive: prompt)
        #expect(throws: ServiceFailure.credentials) { try reopened.load(key: "device") }
        #expect(prompt.calls == ["read device", "replace device"])
    }
}
