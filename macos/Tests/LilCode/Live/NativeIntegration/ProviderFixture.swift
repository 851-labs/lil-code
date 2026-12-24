import Foundation
import LilCodeClient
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
    var project: URL { root.appending(path: "project") }
    var secondProject: URL { root.appending(path: "another-project") }
    var marker: URL { project.appending(path: "fixture.txt") }
    var secondMarker: URL { secondProject.appending(path: "fixture.txt") }

    init(provider: LocalProvider = .codex) throws {
        guard let path = ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"],
            path.hasPrefix("/"), FileManager.default.isExecutableFile(atPath: path)
        else { throw ServiceFailure.missingHelper }
        helper = URL(filePath: path)
        root = try serviceTestDirectory()
        profile = ServiceProfile(url: root.appending(path: "profile"), store: MemoryServiceCredentials())
        selection = LocalSelection(provider: provider, executable: root.appending(path: provider.rawValue))
        do {
            for url in [home, login.deletingLastPathComponent(), project, secondProject] {
                try FileManager.default.createDirectory(
                    at: url, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
            }
            try Data("before\n".utf8).write(to: marker)
            try Data("second\n".utf8).write(to: secondMarker)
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

    /// Only the synthetic foreground HOME gets an inert login marker. The
    /// compiled fixture answers account/read without opening the marker.
    func signIn() throws {
        try Data("{}".utf8).write(to: login, options: .withoutOverwriting)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: login.path)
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
            git.currentDirectoryURL = project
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

    /// A managed host clears HOME. Forbid binding a login in this disposable
    /// profile even if setup accidentally takes the subscription path.
    func managed<Result: Sendable>(
        isolation: isolated (any Actor)? = #isolation, _ operation: (LocalService, String) async throws -> Result
    ) async throws -> Result {
        let controller = ServiceHelper(url: helper)
        let apiOnly = ServiceHelper { args, input in
            if args.first == "api" {
                guard args.count == 8, args[6] != "account.bind" else { throw ServiceFailure.denied }
                if args[6] == "account.save" {
                    guard let end = input.firstIndex(of: 10),
                        let body = try JSONSerialization.jsonObject(with: input.suffix(from: end + 1))
                            as? [String: String],
                        body["auth"] == "apiKey", body["credential"] == "inert-test-value"
                    else { throw ServiceFailure.denied }
                }
            }
            return try await controller.invoke(args, input)
        }
        let service = LocalService(helper: apiOnly, target: .profile(profile), launch: selection.launch)
        let endpoint = try await Task.detached { try await service.ensure() }.value
        let id = try #require(endpoint.instanceID)
        let result: Swift.Result<Result, any Error>
        do {
            result = .success(try await operation(service, id))
        } catch {
            result = .failure(error)
        }
        let vacant = try await Task.detached {
            let deadline = ContinuousClock.now + .seconds(15)
            while true {
                do {
                    try await service.stop(instanceID: id)
                    break
                } catch ServiceFailure.busy where ContinuousClock.now < deadline {
                    try await Task.sleep(for: .milliseconds(50))
                }
            }
            return try await Self.waitForVacancy(service, until: deadline)
        }.value
        try #require(vacant, "The test helper did not release its profile after shutdown")
        // Only remove a failed test's profile after confirming the service exited.
        if case .failure = result { try? FileManager.default.removeItem(at: root) }
        return try result.get()
    }

    static func waitForVacancy(_ service: LocalService, until deadline: ContinuousClock.Instant) async throws
        -> Bool
    {
        // After acknowledging stop the host can briefly hold the launch lock
        // without a socket. Discovery reports that interval as starting.
        var state = try await service.discover()
        while state == .starting && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
            state = try await service.discover()
        }
        return state == .vacant
    }
}
