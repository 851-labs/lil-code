import Foundation
import LilCodeSDK
import Testing

@testable import LilCodeLive

/// An opt-in Rust process with a private profile, in-memory credentials, and
/// a disposable Git repository. No external provider or provider network.
struct RustWorkspace: Sendable {
    static let enabled = ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"] != nil

    let service: LocalService
    let helperURL: URL
    let instanceID: String
    let profileURL: URL
    let projectURL: URL
    let projectID: String
    let accountID: String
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
        let helperURL = URL(fileURLWithPath: path)
        let service = LocalService(
            helperURL: helperURL, profileURL: profile, credentials: credentials,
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
            let accountID = try await saveFakeAccount(
                helper: ServiceHelper(url: helperURL),
                profile: ServiceProfile(url: profile, store: credentials), instanceID: id)
            let owner = SetupOwner(service: service, instanceID: id)
            let projectID = try await owner.trust(path: project.path, projectID: nil)
            let session = try await service.session(
                projectID: projectID, accountID: accountID, scopes: ["read", "run", "approve"])
            try #require(session.endpoint.instanceID == id && session.endpoint.deviceID == endpoint.deviceID)
            let api = try LilCodeAPI(loopback: session.endpoint.url, token: session.token)
            let workspace = RustWorkspace(
                service: service, helperURL: helperURL, instanceID: id, profileURL: profile, projectURL: project,
                projectID: projectID, accountID: accountID, seedCommit: commit,
                session: session, api: api, credentials: credentials)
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

    // Only the test fixture can create a fake provider. Keep the application's
    // setup channel restricted to supported sign-ins and the secure key sheet.
    private static func saveFakeAccount(
        helper: ServiceHelper, profile: ServiceProfile, instanceID: String
    ) async throws -> String {
        let body = try JSONEncoder().encode([
            "requestId": UUID().uuidString, "agent": "fake", "auth": "none", "name": "Test fixture",
        ])
        let command = [
            "api", "--profile", profile.url.path, "--instance", instanceID, "call", "account.save", "-",
        ]
        let reply = try await helper.invoke(command, profile.controlLine() + body)
        let account = try JSONDecoder().decode(SetupOwner.Account.self, from: reply)
        try #require(!account.accountId.isEmpty && account.agent == "fake")
        try #require(account.auth == "none" && account.credentialStatus == "notRequired")
        return account.accountId
    }

    /// Simulate the owner withdrawing access from a second window. Scoped
    /// clients issue their own requests and never retry through this route.
    func withdrawProjectAccess(
        after head: LilCodeAPI.Receipt, requestID: String
    ) async throws -> LilCodeAPI.Receipt {
        let helper = ServiceHelper(url: helperURL)
        let profile = ServiceProfile(url: profileURL, store: credentials)
        let request = try api.prepareTurnStart(
            requestID: requestID, threadID: head.threadID, prompt: "continue without files",
            access: .none, expectedHeadTurnID: head.turnID)
        return try await request.sendNative { method, body in
            guard method == "turn.start" else { throw ServiceFailure.denied }
            return try await helper.invoke(
                ["api", "--profile", profileURL.path, "--instance", instanceID, "call", method, "-"],
                profile.controlLine() + body)
        }
    }

    func waitFor(
        _ receipt: LilCodeAPI.Receipt, status: LilCodeAPI.ThreadSummary.Status,
        matching predicate: @Sendable (LilCodeAPI.Transcript) -> Bool = { _ in true }
    ) async throws -> LilCodeAPI.Transcript {
        let deadline = ContinuousClock.now + .seconds(25)
        repeat {
            let page = try await api.readTranscript(id: receipt.threadID)
            guard page.thread.turnID == receipt.turnID, page.thread.projectID == projectID,
                page.thread.accountID == accountID, page.thread.agent == "fake",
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
        for row in rows
        where row.agent == "fake" && row.accountID == accountID && row.ownerID == session.endpoint.deviceID {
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
