import Darwin
import Foundation
import LilCodeClient
import Testing

@testable import LilCodeLive

struct ProviderSignInTests {
    @Test(arguments: LocalProvider.subscriptions)
    func subscriptionOnlyUsesTheSelectedProvider(_ provider: LocalProvider) async throws {
        let tool = URL(filePath: "/usr/bin/true")
        let selection = LocalSelection(provider: provider, executable: tool)
        let command = try ProviderSignIn.command(for: selection)
        #expect(command.executable == tool)
        #expect(command.arguments == (provider == .codex ? ["login"] : ["auth", "login", "--claudeai"]))
        let scratch = URL(filePath: "/synthetic-directory")
        let environment = command.environment(in: scratch)
        #expect(Set(environment.keys) == ["HOME", "USER", "LOGNAME", "PATH", "TMPDIR"])
        #expect(environment["PATH"] == "/usr/bin:/bin:/usr/sbin:/sbin")
        #expect(environment["TMPDIR"] == scratch.path)

        let key = LocalSelection(provider: provider, executable: tool, keyAccountID: "separate-billing")
        await #expect(throws: LocalSetupError.keyAccountUnavailable) { try await ProviderSignIn.run(key) }

        // A genuine native Apple binary still lacks the provider signature.
        try #require(FileIdentity.executable(tool) != nil)
        await #expect(throws: LocalSetupError.missingTool(provider)) {
            try await ProviderSignIn.run(selection)
        }
    }

    @Test func writableAndScriptExecutablesCannotLaunch() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let file = try fixture.install("bin/true")
        let command = Self.inert(file.path)
        try await command.run()
        try FileManager.default.setAttributes([.posixPermissions: 0o777], ofItemAtPath: file.path)
        await #expect(throws: LocalSetupError.missingTool(.codex)) { try await command.run() }

        try FileManager.default.removeItem(at: file)
        try "#!/usr/bin/true\n".write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        await #expect(throws: LocalSetupError.missingTool(.codex)) { try await command.run() }
    }

    @Test func loginInheritsNeitherStdioNorTheWorkingDirectory() async throws {
        for fd in 0...2 {
            try await Self.inert("/bin/test", ["/dev/fd/\(fd)", "-ef", "/dev/null"]).run()
        }
        let current = FileManager.default.currentDirectoryPath
        try await Self.inert("/bin/test", ["!", ".", "-ef", current]).run()
        await #expect(throws: LocalSetupError.signInRequired(.codex)) {
            try await Self.inert("/usr/bin/printenv", ["PWD"]).run()
        }
    }

    @Test func failureAndTimeoutReportOnlyTheProvider() async throws {
        await #expect(throws: LocalSetupError.signInRequired(.codex)) {
            try await Self.inert("/usr/bin/false").run()
        }
        await #expect(throws: LocalSetupError.signInRequired(.codex)) {
            try await Self.inert("/bin/sleep", ["30"]).run(timeout: .milliseconds(25))
        }
    }

    @Test func cancellingBeforeValidationDoesNotStartTheLogin() async throws {
        let operation = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            try await Self.inert("/usr/bin/true").run { _, _ in Issue.record("Started after cancellation") }
        }
        await #expect(throws: CancellationError.self) { try await operation.value }
    }

    @Test func cancellationReapsOnlyTheOwnedChildAndRemovesItsScratchDirectory() async throws {
        let first = try await Self.startSleeper()
        defer { first.task.cancel() }
        let other = try await Self.startSleeper()
        defer { other.task.cancel() }
        #expect(first.directory != other.directory)
        let mode = try FileManager.default.attributesOfItem(atPath: first.directory.path)[.posixPermissions]
        #expect(mode as? Int == 0o700)

        first.task.cancel()
        await #expect(throws: CancellationError.self) { try await first.task.value }
        let reaped = waitpid(first.pid, nil, WNOHANG) == -1 && errno == ECHILD
        #expect(reaped)
        #expect(!FileManager.default.fileExists(atPath: first.directory.path))
        #expect(kill(other.pid, 0) == 0)
        #expect(FileManager.default.fileExists(atPath: other.directory.path))

        other.task.cancel()
        await #expect(throws: CancellationError.self) { try await other.task.value }
        #expect(!FileManager.default.fileExists(atPath: other.directory.path))
    }

    // Exercise the same suspended launch and signature checks using only signed
    // system utilities. No provider, shell, login data or network is required.
    private static func inert(_ path: String, _ arguments: [String] = []) -> ProviderSignIn.Command {
        let executable = URL(filePath: path)
        return ProviderSignIn.Command(
            provider: .codex, executable: executable, arguments: arguments,
            signature: #"anchor apple and identifier "com.apple.\#(executable.lastPathComponent)""#)
    }

    private static func startSleeper() async throws -> (task: Task<Void, Error>, pid: pid_t, directory: URL) {
        let (events, continuation) = AsyncStream<(pid_t, URL)>.makeStream()
        let task = Task {
            defer { continuation.finish() }
            try await inert("/bin/sleep", ["30"]).run { pid, directory in
                continuation.yield((pid, directory))
            }
        }
        var iterator = events.makeAsyncIterator()
        let event = await iterator.next()
        let (pid, directory) = try #require(event)
        return (task, pid, directory)
    }
}
