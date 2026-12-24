import Foundation
import LilCodeSDK
import Synchronization
import Testing

@testable import LilCodeLive

struct GrantReplayTests {
    /// Across controller launches only the profile credentials and the
    /// device registration survive. A grant must come from the helper.
    private struct ProfileKeys: ServiceCredentialsStore {
        private let memory = MemoryServiceCredentials()

        private func checked(_ key: String) throws -> String {
            guard !key.hasPrefix("grant-") else {
                Issue.record("Client grants must stay out of the credential store")
                throw ServiceFailure.credentials
            }
            return key
        }

        func load(key: String) throws -> Data? { try memory.load(key: checked(key)) }
        func insert(_ data: Data, key: String) throws -> Bool { try memory.insert(data, key: checked(key)) }
        func replace(_ data: Data, key: String) throws { try memory.replace(data, key: checked(key)) }
    }

    @Test(.enabled(if: RustWorkspace.enabled), .timeLimit(.minutes(1)))
    func freshControllersReplayOneGrantWithoutRestoringRevokedAccess() async throws {
        let path = try #require(ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"])
        let executable = ServiceHelper(url: URL(fileURLWithPath: path))
        let folder = try serviceTestDirectory()
        let profile = ServiceProfile(url: folder.appending(path: "profile"), store: ProfileKeys())
        let issues = Mutex(0)
        let helper = ServiceHelper { arguments, input in
            if arguments.suffix(3) == ["call", "client.issue", "-"] { issues.withLock { $0 += 1 } }
            return try await executable.invoke(arguments, input)
        }
        func controller() -> LocalService { LocalService(helper: helper, target: .profile(profile)) }

        var owner = controller()
        let result: Result<Void, Error>
        do {
            let first = try await owner.session()
            let instance = try #require(first.endpoint.instanceID)
            let client = try #require(first.clientID)
            let attached = try await controller().session()
            try #require(attached.endpoint.instanceID == instance)
            try requireSameGrant(attached, as: first)

            try await owner.stop(instanceID: instance)
            owner = controller()
            let restarted = try await owner.session()
            let replacement = try #require(restarted.endpoint.instanceID)
            try #require(replacement != instance && restarted.endpoint.deviceID == first.endpoint.deviceID)
            try requireSameGrant(restarted, as: first)
            let api = try LilCodeAPI(loopback: restarted.endpoint.url, token: restarted.token)
            let grant = try await api.currentClient()
            try #require(grant.clientID == client && grant.scopes == ["read"])

            // Only this fixture uses the private owner channel to revoke.
            let request = try JSONEncoder().encode(["requestId": UUID().uuidString, "clientId": client])
            _ = try await executable.invoke(
                ["api", "--profile", profile.url.path, "--instance", replacement, "call", "client.revoke", "-"],
                profile.controlLine() + request)
            try await requireRevoked(restarted)
            let replayed = try await controller().session()
            try requireSameGrant(replayed, as: first)
            try await requireRevoked(replayed)
            #expect(issues.withLock { $0 } == 4)
            result = .success(())
        } catch {
            result = .failure(error)
        }

        // Cancellation must not leave a running helper or delete its live profile.
        try await Task.detached { [owner] in
            if case .ready(let endpoint) = try await owner.discover(), let instance = endpoint.instanceID {
                try await owner.stop(instanceID: instance)
            }
            try #require(try await owner.discover() == .vacant)
            try FileManager.default.removeItem(at: folder)
        }.value
        try result.get()
    }

    private func requireSameGrant(_ session: ServiceSession, as first: ServiceSession) throws {
        // Keep the bearer out of Swift Testing's expression diagnostics.
        let same = session.clientID == first.clientID && session.token == first.token
        try #require(same)
    }

    private func requireRevoked(_ session: ServiceSession) async throws {
        let api = try LilCodeAPI(loopback: session.endpoint.url, token: session.token)
        do {
            _ = try await api.currentClient()
            Issue.record("The revoked client still has access")
        } catch LilCodeAPI.Failure.server(401, _, _) {}
    }
}
