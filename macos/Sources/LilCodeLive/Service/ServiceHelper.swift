import Foundation
import LilCodeSDK

/// Every command runs the short-lived controller. The Rust service detaches
/// itself and owns its own lifetime, including after a cancelled launch.
struct ServiceHelper: Sendable {
    let invoke: @Sendable (_ arguments: [String], _ input: Data) async throws -> Data

    init(invoke: @escaping @Sendable ([String], Data) async throws -> Data) {
        self.invoke = invoke
    }

    init(url: URL) {
        self.init { arguments, input in
            try Task.checkCancellation()
            let files = FileManager.default
            guard url.isFileURL, files.isExecutableFile(atPath: url.path),
                let metadata = try? files.attributesOfItem(atPath: url.path),
                metadata[.type] as? FileAttributeType == .typeRegular,
                let owner = metadata[.ownerAccountID] as? Int, owner == 0 || owner == getuid(),
                let permissions = metadata[.posixPermissions] as? Int, permissions & 0o022 == 0,
                (try? files.destinationOfSymbolicLink(atPath: url.deletingLastPathComponent().path)) == nil
            else { throw ServiceFailure.missingHelper }

            let process = Process()
            let stdin = Pipe()
            let stdout = Pipe()
            let stderr = Pipe()
            process.executableURL = url
            process.arguments = ["service"] + arguments
            process.environment = [:]
            process.currentDirectoryURL = URL(fileURLWithPath: "/")
            process.standardInput = stdin
            process.standardOutput = stdout
            process.standardError = stderr
            // A rejected command may close stdin before we finish writing.
            guard fcntl(stdin.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else {
                throw ServiceFailure.unavailable
            }
            // Install the completion handler before launch. Blocking a different
            // thread in waitUntilExit can miss a fast controller's run-loop notification.
            let (exits, completion) = AsyncStream<Int32>.makeStream()
            process.terminationHandler = { finished in
                completion.yield(finished.terminationStatus)
                completion.finish()
            }
            do {
                try process.run()
            } catch {
                throw ServiceFailure.missingHelper
            }

            let deadline = Task {
                try await Task.sleep(for: .seconds(75))
                if process.isRunning { process.terminate() }
            }
            defer { deadline.cancel() }
            return try await withTaskCancellationHandler {
                // Drain both pipes while sending input. Large responses and
                // prompts must not block the cooperative executor or each other.
                async let response = read(stdout.fileHandleForReading, limit: 64 << 20)
                async let diagnostic = read(stderr.fileHandleForReading, limit: 64 << 10)
                async let sent = blocking {
                    let writer = stdin.fileHandleForWriting
                    defer { try? writer.close() }
                    return (try? writer.write(contentsOf: input)) != nil
                }
                var iterator = exits.makeAsyncIterator()
                let status = await iterator.next()
                let (output, error, written) = await (response, diagnostic, sent)
                try Task.checkCancellation()
                guard status == 0 else {
                    // The same head conflict as a scoped SDK call. Never
                    // forward any server-supplied diagnostic to the composer.
                    if arguments.first == "api", arguments.suffix(3) == ["call", "turn.start", "-"],
                        error?.starts(with: "Error: HTTP 409 stale_turn ".utf8) == true
                    {
                        throw LilCodeAPI.Failure.server(status: 409, code: "stale_turn", message: nil)
                    }
                    throw ServiceFailure(diagnostic: error)
                }
                guard written, let output else { throw ServiceFailure.invalidResponse }
                return output
            } onCancel: {
                if process.isRunning { process.terminate() }
            }
        }
    }
}

private func blocking<Value: Sendable>(_ operation: @escaping @Sendable () -> Value) async -> Value {
    await withCheckedContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: operation()) }
    }
}

private func read(_ handle: FileHandle, limit: Int) async -> Data? {
    await blocking {
        defer { try? handle.close() }
        var data = Data()
        do {
            while let chunk = try handle.read(upToCount: 64 << 10), !chunk.isEmpty {
                guard data.count + chunk.count <= limit else { return nil }
                data.append(chunk)
            }
            return data
        } catch {
            return nil
        }
    }
}

extension ServiceFailure {
    /// The CLI emits human-readable errors. Recognize a small set of safe
    /// states, and discard everything else, including any reflected input.
    fileprivate init(diagnostic data: Data?) {
        let message = data.map { String(decoding: $0, as: UTF8.self) } ?? ""
        if message.contains("Service busy") {
            self = .busy
        } else if message.hasPrefix("Error: HTTP 409 reauth_required ")
            || message.contains("authentication failed") || message.contains("lacks thread read access")
            || message.contains("HTTP 401 ") || message.contains("HTTP 403 ")
        {
            self = .denied
        } else if message.contains("instance changed") || message.contains("Unexpected server identity") {
            self = .changed
        } else if message.contains("different launch options") {
            self = .configurationMismatch
        } else if message.contains("Incompatible") || message.contains("Missing required thread methods") {
            self = .incompatible
        } else if message.contains("Profile in use") {
            self = .occupied
        } else {
            self = .unavailable
        }
    }
}
