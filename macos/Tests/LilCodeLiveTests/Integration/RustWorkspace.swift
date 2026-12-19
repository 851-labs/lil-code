import Foundation
import LilCodeSDK
import Testing

@testable import LilCodeLive

/// An opt-in Rust process with a private profile, in-memory credentials, and
/// a disposable Git repository. No external provider or provider network.
struct RustWorkspace: Sendable {
    static let enabled = ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"] != nil

    let service: LocalService
    let instanceID: String
    let profileURL: URL
    let projectURL: URL
    let projectID: String
    let seedCommit: String
    let session: ServiceSession
    let api: LilCodeAPI
    let credentials: MemoryServiceCredentials

    private enum Failure: Error {
        case git, unexpectedTurn
        case unexpectedStatus(String)
        case timeout
    }

    static func withWorkspace(
        isolation: isolated (any Actor)? = #isolation, _ test: (RustWorkspace) async throws -> Void
    ) async throws {
        let path = try #require(ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"])
        try #require(path.hasPrefix("/") && FileManager.default.isExecutableFile(atPath: path))
        let root = try serviceTestDirectory()
        let profile = root.appending(path: "profile")
        let project = root.appending(path: "project")
        let credentials = MemoryServiceCredentials()
        let service = LocalService(
            helperURL: URL(fileURLWithPath: path), profileURL: profile, credentials: credentials,
            launch: ServiceLaunch(providerNetwork: false))
        var instanceID: String?
        var fixture: RustWorkspace?
        var failure: (any Error)?
        do {
            let commit = try seed(project)
            try Task.checkCancellation()
            // Even when a test is cancelled mid-launch, capture the instance
            // that was started so teardown can authenticate its exact stop.
            let endpoint = try await Task.detached { try await service.ensure() }.value
            let id = try #require(endpoint.instanceID)
            instanceID = id
            let body = try JSONSerialization.data(withJSONObject: [
                "requestId": UUID().uuidString, "path": project.path, "trusted": true,
            ])
            let reply = try await service.ownerCall("project.register", body: body, instanceID: id)
            struct Project: Decodable { let projectId: String }
            let projectID = try JSONDecoder().decode(Project.self, from: reply).projectId
            let session = try await service.session(projectID: projectID, scopes: ["read", "run", "approve"])
            try #require(session.endpoint.instanceID == id && session.endpoint.deviceID == endpoint.deviceID)
            let api = try LilCodeAPI(loopback: session.endpoint.url, token: session.token)
            let workspace = RustWorkspace(
                service: service, instanceID: id, profileURL: profile, projectURL: project,
                projectID: projectID, seedCommit: commit, session: session, api: api, credentials: credentials)
            fixture = workspace
            try await test(workspace)
        } catch {
            failure = error
        }

        try await Task.detached { [instanceID, fixture] in
            try await cleanup(root: root, service: service, instanceID: instanceID, fixture: fixture)
        }.value
        if let failure { throw failure }
    }

    func waitFor(
        _ receipt: LilCodeAPI.Receipt, status: LilCodeAPI.ThreadSummary.Status,
        matching predicate: @Sendable (LilCodeAPI.Transcript) -> Bool = { _ in true }
    ) async throws -> LilCodeAPI.Transcript {
        let deadline = ContinuousClock.now + .seconds(25)
        repeat {
            let page = try await api.readTranscript(id: receipt.threadID)
            guard page.thread.turnID == receipt.turnID, page.thread.projectID == projectID,
                page.thread.ownerID == session.endpoint.deviceID
            else { throw Failure.unexpectedTurn }
            if page.thread.knownStatus == status && predicate(page) { return page }
            switch page.thread.knownStatus {
            case .running, .waiting, .stopping: try await Task.sleep(for: .milliseconds(25))
            default: throw Failure.unexpectedStatus(page.thread.status)
            }
        } while ContinuousClock.now < deadline
        throw Failure.timeout
    }

    /// Only touch the exact fixture instance. Never launch an instance for
    /// cleanup or remove a profile while its process might still be using it.
    private static func cleanup(
        root: URL, service: LocalService, instanceID: String?, fixture: RustWorkspace?
    ) async throws {
        // A seed or helper validation failure can happen before a profile exists.
        if instanceID == nil && !FileManager.default.fileExists(atPath: root.appending(path: "profile").path) {
            try FileManager.default.removeItem(at: root)
            return
        }
        let deadline = ContinuousClock.now + .seconds(25)
        var stopped = false
        repeat {
            switch try await service.discover() {
            case .vacant:
                try FileManager.default.removeItem(at: root)
                return
            case .starting: break
            case .ready(let current):
                guard let instanceID, current.instanceID == instanceID else { throw ServiceFailure.changed }
                if !stopped {
                    do {
                        try await service.stop(instanceID: instanceID)
                        stopped = true
                    } catch ServiceFailure.busy {
                        try await fixture?.cancelUnfinishedTurns()
                    }
                }
            default: throw ServiceFailure.changed
            }
            try await Task.sleep(for: .milliseconds(50))
        } while ContinuousClock.now < deadline
        throw Failure.timeout
    }

    private func cancelUnfinishedTurns() async throws {
        let rows = try await api.listThreads(projectID: projectID, includeArchived: true)
        for row in rows where row.agent == "fake" && row.ownerID == session.endpoint.deviceID {
            guard row.knownStatus == .running || row.knownStatus == .waiting else { continue }
            do {
                try await api.prepareTurnCancel(threadID: row.threadID, turnID: row.turnID).send()
            } catch LilCodeAPI.Failure.server(409, "stale_turn", _) {
                // The turn finished between listing and cancellation.
            }
        }
    }

    private static func seed(_ project: URL) throws -> String {
        try FileManager.default.createDirectory(at: project, withIntermediateDirectories: false)
        func git(_ arguments: String...) throws -> String {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
            process.currentDirectoryURL = project
            process.environment = [
                "HOME": project.path, "PATH": "/usr/bin:/bin", "GIT_CONFIG_GLOBAL": "/dev/null",
                "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
            ]
            process.arguments = arguments
            let output = Pipe()
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            try process.run()
            let data = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0 else { throw Failure.git }
            return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        _ = try git("init", "--quiet", "--template=", "--initial-branch=main")
        try Data("original\n".utf8).write(to: project.appending(path: "notes.txt"))
        _ = try git("add", "notes.txt")
        _ = try git(
            "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
            "commit", "--quiet", "--no-gpg-sign", "-m", "Seed disposable checkout")
        return try git("rev-parse", "HEAD")
    }
}
