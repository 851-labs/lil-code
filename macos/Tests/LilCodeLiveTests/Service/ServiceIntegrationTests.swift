import Foundation
import Synchronization
import Testing

@testable import LilCodeLive

struct ServiceIntegrationTests {
    @Test(.enabled(if: ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"] != nil))
    func rustControllerSharesOneGrantAndSurvivesTheClient() async throws {
        let path = try #require(ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"])
        let helper = URL(fileURLWithPath: path)
        let folder = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let profile = folder.appending(path: "profile")
        let credentials = MemoryServiceCredentials()
        let wrong = MemoryServiceCredentials()
        _ = try ServiceProfile(url: profile, store: wrong).load(allowCreation: true)

        let executable = ServiceHelper(url: helper)
        let operations = Mutex([String]())
        let traced = ServiceHelper { args, input in
            operations.withLock { $0.append(args[0]) }
            return try await executable.invoke(args, input)
        }
        let service = LocalService(
            helper: traced, target: .profile(ServiceProfile(url: profile, store: credentials)))
        #expect(try await service.discover() == .vacant)
        #expect(!FileManager.default.fileExists(atPath: profile.path))
        do {
            let sessions = try await withThrowingTaskGroup(of: ServiceSession.self) { group in
                for _ in 0..<4 { group.addTask { try await service.session() } }
                var sessions: [ServiceSession] = []
                for try await session in group { sessions.append(session) }
                return sessions
            }
            let first = try #require(sessions.first)
            let instance = try #require(first.endpoint.instanceID)
            let shared = sessions.allSatisfy {
                $0.endpoint.instanceID == instance && $0.clientID == first.clientID && $0.token == first.token
            }
            #expect(shared)
            let commands = operations.withLock { $0 }
            #expect(commands == ["discover", "discover", "ensure", "api"])
            let wrongOwner = LocalService(helperURL: helper, profileURL: profile, credentials: wrong)
            await #expect(throws: ServiceFailure.denied) { try await wrongOwner.ensure() }
            await #expect(throws: ServiceFailure.denied) { try await wrongOwner.stop(instanceID: instance) }

            let reader = LocalService(
                helperURL: helper, externalURL: first.endpoint.url, deviceID: first.endpoint.deviceID,
                token: first.token)
            let external = try await reader.session()
            #expect(external.endpoint.instanceID == nil)
            #expect(external.clientID == nil)
            await #expect(throws: ServiceFailure.denied) { try await reader.stop(instanceID: instance) }

            // A second app has its own controller and uses the same protected profile.
            let second = LocalService(helperURL: helper, profileURL: profile, credentials: credentials)
            let attached = try await second.ensure()
            #expect(!attached.started && attached.instanceID == instance)
            try await service.stop(instanceID: instance)
            let replacement = try await service.session()
            let newID = try #require(replacement.endpoint.instanceID)
            #expect(newID != instance)
            #expect(replacement.endpoint.deviceID == first.endpoint.deviceID)
            let replayed = replacement.clientID == first.clientID && replacement.token == first.token
            #expect(replayed)
            let issueCount = operations.withLock { $0.filter { $0 == "api" }.count }
            #expect(issueCount == 1)
            await #expect(throws: ServiceFailure.changed) { try await second.stop(instanceID: instance) }
            try await service.stop(instanceID: newID)
        } catch {
            // Never launch a process just to clean it up.
            if case .ready(let observed) = try? await service.discover(), let id = observed.instanceID {
                try? await service.stop(instanceID: id)
            }
            throw error
        }
    }
}

func serviceTestDirectory() throws -> URL {
    let folder = URL.temporaryDirectory.resolvingSymlinksInPath().appending(
        path: "lil-code-service-" + UUID().uuidString)
    try FileManager.default.createDirectory(
        at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    return folder
}
