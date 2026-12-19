import Foundation
import Testing

@testable import LilCodeLive

/// Every path, provider binary and credential belongs to one disposable test.
/// Only the explicitly supplied Rust executable is shared with the caller.
struct ProviderFixture: Sendable {
    let root: URL
    let helper: URL
    let profile: ServiceProfile
    let selection: LocalSelection
    var setup: LocalSetup { LocalSetup(settingsURL: root.appending(path: "local.json")) }
    var home: URL { root.appending(path: "home") }
    var login: URL { home.appending(path: ".codex/auth.json") }
    var marker: URL { selection.project.appending(path: "fixture.txt") }

    init(provider: LocalProvider = .codex) throws {
        guard let path = ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"],
            path.hasPrefix("/"), FileManager.default.isExecutableFile(atPath: path)
        else { throw ServiceFailure.missingHelper }
        helper = URL(filePath: path)
        root = try serviceTestDirectory()
        profile = ServiceProfile(url: root.appending(path: "profile"), store: MemoryServiceCredentials())
        selection = LocalSelection(
            provider: provider, executable: root.appending(path: provider.rawValue),
            project: root.appending(path: "project"))
        do {
            for url in [home, login.deletingLastPathComponent(), selection.project] {
                try FileManager.default.createDirectory(
                    at: url, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
            }
            try Data("before\n".utf8).write(to: marker)
            let source = URL(filePath: #filePath).deletingLastPathComponent()
            let files =
                provider == .codex
                ? ["CodexFixture.swift", "ProjectScenario.swift"] : ["UnsignedClaudeFixture.swift"]
            let compiler = Process()
            compiler.executableURL = URL(filePath: "/usr/bin/xcrun")
            compiler.currentDirectoryURL = root
            compiler.environment = ["HOME": home.path, "TMPDIR": root.path, "PATH": "/usr/bin:/bin"]
            compiler.arguments =
                [
                    "swiftc", "-parse-as-library", "-D", "LIL_CODE_FIXTURE", "-module-cache-path",
                    root.appending(path: "modules").path,
                ] + files.map { source.appending(path: $0).path } + ["-o", selection.executable.path]
            try compiler.run()
            compiler.waitUntilExit()
            try #require(compiler.terminationStatus == 0)
            try FileManager.default.setAttributes(
                [.posixPermissions: 0o700], ofItemAtPath: selection.executable.path)
        } catch {
            try? FileManager.default.removeItem(at: root)
            throw error
        }
    }

    func trackMarker() throws {
        for arguments in [
            ["init", "--quiet", "--template=", "--initial-branch=main"],
            ["add", "fixture.txt"],
            [
                "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                "commit", "--quiet", "--no-gpg-sign", "-m", "Track test marker",
            ],
        ] {
            let git = Process()
            git.executableURL = URL(filePath: "/usr/bin/git")
            git.currentDirectoryURL = selection.project
            git.environment = [
                "HOME": home.path, "PATH": "/usr/bin:/bin", "GIT_CONFIG_GLOBAL": "/dev/null",
                "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
            ]
            git.arguments = arguments
            git.standardInput = FileHandle.nullDevice
            git.standardError = FileHandle.nullDevice
            try git.run()
            git.waitUntilExit()
            try #require(git.terminationStatus == 0)
        }
    }

    /// A managed host clears HOME, then resolves the real macOS user's home.
    /// Exercise managed launch only for an explicitly configured API account.
    /// This seed travels on the private control pipe and never through setup.
    func seedCodingAccount(instanceID: String) async throws {
        let body = try JSONEncoder().encode([
            "requestId": "fixture-seed", "agent": "codex", "name": "Fixture", "credential": "inert-test-value",
        ])
        let command = [
            "api", "--profile", profile.url.path, "--instance", instanceID, "call", "account.save", "-",
        ]
        _ = try await ServiceHelper(url: helper).invoke(command, profile.controlLine() + body)
    }

    func managed<Result: Sendable>(
        isolation: isolated (any Actor)? = #isolation, _ operation: (LocalService, String) async throws -> Result
    ) async throws -> Result {
        let service = LocalService(
            helperURL: helper, profileURL: profile.url, credentials: profile.store, launch: selection.launch)
        let endpoint = try await Task.detached { try await service.ensure() }.value
        let id = try #require(endpoint.instanceID)
        let result: Swift.Result<Result, any Error>
        do {
            result = .success(try await operation(service, id))
        } catch {
            result = .failure(error)
        }
        try await Task.detached {
            let deadline = ContinuousClock.now + .seconds(15)
            while true {
                do {
                    try await service.stop(instanceID: id)
                    break
                } catch ServiceFailure.busy where ContinuousClock.now < deadline {
                    try await Task.sleep(for: .milliseconds(50))
                }
            }
            try #require(try await service.discover() == .vacant)
        }.value
        // Only remove a failed test's profile after confirming the service exited.
        if case .failure = result { try? FileManager.default.removeItem(at: root) }
        return try result.get()
    }
}
