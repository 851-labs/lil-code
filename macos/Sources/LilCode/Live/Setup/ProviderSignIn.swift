import Darwin
import Foundation
import LilCodeClient
import Security
import Synchronization

/// Only the explicit Sign In action may run a login. A successful exit
/// still requires the usual server-side account binding and inspection.
enum ProviderSignIn {
    static func run(_ selection: LocalSelection) async throws {
        try Task.checkCancellation()
        try await command(for: selection).run()
    }

    static func command(for selection: LocalSelection) throws -> Command {
        guard selection.isValid, selection.isSubscription else { throw LocalSetupError.keyAccountUnavailable }

        // Unlike sandboxed inspection, login needs the real provider store
        // and permission to open a browser. Require the vendor's signed CLI.
        let arguments: [String]
        let signature: String
        switch selection.provider {
        case .opencode: throw LocalSetupError.keyAccountUnavailable
        case .codex:
            arguments = ["login"]
            signature =
                #"anchor apple generic and identifier "codex""#
                + #" and certificate leaf[subject.OU] = "2DC432GLL2""#
        case .claude:
            arguments = ["auth", "login", "--claudeai"]
            signature =
                #"anchor apple generic and identifier "com.anthropic.claude-code""#
                + #" and certificate leaf[subject.O] = "Anthropic PBC""#
                + #" and certificate leaf[subject.OU] = "Q6L2SF6YDW""#
        }
        return Command(
            provider: selection.provider, executable: selection.executable, arguments: arguments,
            signature: signature)
    }

    struct Command: Sendable {
        let provider: LocalProvider
        let executable: URL
        let arguments: [String]
        let signature: String

        private var invalid: LocalSetupError { .missingTool(provider) }
        private var failed: LocalSetupError { .signInRequired(provider) }

        func run(
            timeout: Duration = .seconds(300), started: @Sendable (pid_t, URL) -> Void = { _, _ in }
        ) async throws {
            try Task.checkCancellation()
            let scratch = try makeDirectory()
            defer { try? FileManager.default.removeItem(at: scratch) }
            let child = Child()
            do {
                try await withTaskCancellationHandler {
                    let pid = try launch(in: scratch, owner: child)
                    let (exits, continuation) = AsyncStream<Void>.makeStream()
                    let watcher = DispatchSource.makeProcessSource(identifier: pid, eventMask: .exit)
                    watcher.setEventHandler { continuation.yield(()) }
                    watcher.activate()
                    let deadline = Task {
                        try await Task.sleep(for: timeout)
                        continuation.finish()
                    }
                    defer {
                        deadline.cancel()
                        watcher.cancel()
                        continuation.finish()
                    }
                    try Task.checkCancellation()
                    guard kill(pid, SIGCONT) == 0 else { throw failed }
                    started(pid, scratch)
                    var iterator = exits.makeAsyncIterator()
                    let exited = await iterator.next() != nil
                    try Task.checkCancellation()
                    guard exited else { throw failed }
                } onCancel: {
                    // The app can quit immediately after cancelling its setup
                    // task. Signal the login before returning to the caller.
                    child.stop()
                }
            } catch {
                child.stop()
                _ = child.reap()
                try Task.checkCancellation()
                throw error
            }
            let success = child.reap()
            try Task.checkCancellation()
            guard success else { throw failed }
        }

        /// Only the launching task reaps this PID. Serialize signal delivery
        /// with removing ownership so a late cancellation cannot target a
        /// reused PID, another window's login, or the user's browser.
        private final class Child: Sendable {
            private let owned = Mutex<pid_t?>(nil)

            func start(_ spawn: () throws -> pid_t) throws -> pid_t {
                try owned.withLock { current in
                    try Task.checkCancellation()
                    let pid = try spawn()
                    current = pid
                    return pid
                }
            }

            func stop() {
                owned.withLock { if let pid = $0 { kill(pid, SIGKILL) } }
            }

            func reap() -> Bool {
                let pid = owned.withLock { current in
                    defer { current = nil }
                    return current
                }
                guard let pid else { return false }
                var status: Int32 = 0
                var result: pid_t
                repeat { result = waitpid(pid, &status, 0) } while result == -1 && errno == EINTR
                return result == pid && status == 0
            }
        }

        private func makeDirectory() throws -> URL {
            // Ignore project-supplied TMPDIR and use a fresh private folder
            // in the per-user macOS temporary directory.
            var path = [CChar](repeating: 0, count: Int(PATH_MAX))
            let length = confstr(_CS_DARWIN_USER_TEMP_DIR, &path, path.count)
            guard length > 1, length <= path.count,
                let root = String(validating: path.prefix(length - 1), as: UTF8.self)
            else {
                throw failed
            }
            let directory = URL(filePath: root).appending(path: UUID().uuidString, directoryHint: .isDirectory)
            guard mkdir(directory.path, 0o700) == 0 else { throw failed }
            return directory
        }

        private func launch(in directory: URL, owner: Child) throws -> pid_t {
            guard let identity = FileIdentity.executable(executable) else { throw invalid }
            let target = executable.resolvingSymlinksInPath()
            var requirement: SecRequirement?
            var code: SecStaticCode?
            let flags = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures)
            guard FileIdentity.executable(target) == identity,
                SecRequirementCreateWithString(signature as CFString, [], &requirement) == errSecSuccess,
                let requirement,
                SecStaticCodeCreateWithPath(target as CFURL, [], &code) == errSecSuccess, let code,
                SecStaticCodeCheckValidity(code, flags.union(.noNetworkAccess), requirement) == errSecSuccess
            else { throw invalid }

            let pid = try owner.start { try spawnSuspended(target, in: directory) }
            // Verify the actual loaded image before it can run, even if a
            // symlink or signed file was replaced during validation.
            let attributes = [kSecGuestAttributePid: pid] as CFDictionary
            var child: SecCode?
            guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &child) == errSecSuccess, let child,
                SecCodeCheckValidity(child, .noNetworkAccess, requirement) == errSecSuccess,
                FileIdentity.executable(executable) == identity
            else { throw invalid }
            return pid
        }

        func environment(in directory: URL) -> [String: String] {
            [
                "HOME": URL.homeDirectory.path, "USER": NSUserName(), "LOGNAME": NSUserName(),
                "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "TMPDIR": directory.path,
            ]
        }

        private func spawnSuspended(_ target: URL, in directory: URL) throws -> pid_t {
            var actions: posix_spawn_file_actions_t?
            guard posix_spawn_file_actions_init(&actions) == 0 else { throw failed }
            defer { posix_spawn_file_actions_destroy(&actions) }
            var attributes: posix_spawnattr_t?
            guard posix_spawnattr_init(&attributes) == 0 else { throw failed }
            defer { posix_spawnattr_destroy(&attributes) }

            // Do not pipe login URLs, codes, diagnostics or credentials
            // through Lil Code. Do not pass any open application descriptors.
            let flags = Int16(POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_START_SUSPENDED)
            guard posix_spawnattr_setflags(&attributes, flags) == 0,
                posix_spawn_file_actions_addchdir_np(&actions, directory.path) == 0,
                posix_spawn_file_actions_addopen(&actions, STDIN_FILENO, "/dev/null", O_RDONLY, 0) == 0,
                posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0) == 0,
                posix_spawn_file_actions_addopen(&actions, STDERR_FILENO, "/dev/null", O_WRONLY, 0) == 0
            else { throw failed }

            let argv = ([target.path] + arguments).map { strdup($0) }
            let env = environment(in: directory).map { strdup("\($0.key)=\($0.value)") }
            defer { for value in argv + env { free(value) } }
            var pid: pid_t = 0
            guard !argv.contains(nil), !env.contains(nil),
                posix_spawn(&pid, target.path, &actions, &attributes, argv + [nil], env + [nil]) == 0, pid > 0
            else { throw failed }
            return pid
        }
    }
}
