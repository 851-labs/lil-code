import Foundation
import LilCodeSDK
import Testing

@testable import LilCodeLive

extension ProviderFixture {
    /// A native turn must see only the synthetic login in this temporary HOME.
    /// Use the actual foreground Rust server for this test, including restarts.
    /// Adapt its private owner connection to LocalService's injected helper.
    func foreground<Result: Sendable>(
        credentials: (any ServiceCredentialsStore)? = nil,
        isolation: isolated (any Actor)? = #isolation, _ operation: (LocalService) async throws -> Result
    ) async throws -> Result {
        guard let password = try profile.load(allowCreation: true).passphrase else {
            throw ServiceFailure.credentials
        }
        let process = Process()
        process.executableURL = helper
        // Rust requires provider networking for login checks. The executable
        // selected here only speaks JSON over the inherited pipes.
        process.arguments = [
            "serve", "--profile", profile.url.path, "--peer-bind", "127.0.0.1:0",
            "--print-token", "--passphrase-stdin", "--" + selection.provider.rawValue, selection.executable.path,
            "--provider-network",
        ]
        process.environment = ["HOME": home.path, "TMPDIR": root.path]
        process.currentDirectoryURL = root
        let input = Pipe()
        let output = Pipe()
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        let writer = input.fileHandleForWriting
        guard fcntl(writer.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else { throw ServiceFailure.unavailable }
        let (exits, exit) = AsyncStream<Bool>.makeStream(bufferingPolicy: .bufferingOldest(1))
        process.terminationHandler = { child in
            exit.yield(child.terminationReason == .exit && child.terminationStatus == 0)
            exit.finish()
        }
        try process.run()
        let timeout = Task.detached {
            try await Task.sleep(for: .seconds(60))
            if process.isRunning { process.terminate() }
        }
        let result: Swift.Result<Result, Error>
        do {
            try writer.write(contentsOf: Data((password + "\n").utf8))
            try writer.close()
            var line = Data()
            while line.count < 4096, let byte = try output.fileHandleForReading.read(upToCount: 1),
                byte.first != 10
            {
                line.append(byte)
            }
            guard let server = try? JSONDecoder().decode(ForegroundLogin.self, from: line) else {
                throw ServiceFailure.unavailable
            }
            let client = ServiceProfile(url: profile.url, store: credentials ?? profile.store)
            let service = try await server.controller(profile: client, launch: selection.launch)
            result = .success(try await operation(service))
        } catch { result = .failure(error) }
        timeout.cancel()
        if process.isRunning { process.terminate() }
        let deadline = Task.detached {
            try await Task.sleep(for: .seconds(8))
            exit.finish()
        }
        var iterator = exits.makeAsyncIterator()
        let exitedNormally = await iterator.next()
        deadline.cancel()
        #expect(exitedNormally == true, "Isolated provider fixture did not exit cleanly")
        return try result.get()
    }
}

private struct ForegroundLogin: Decodable, Sendable {
    let url: URL
    let token: String

    func controller(profile: ServiceProfile, launch: ServiceLaunch) async throws -> LocalService {
        let owner = try LilCodeAPI(loopback: url, token: token)
        let device = try await owner.hello().deviceID
        let instance = UUID().uuidString.lowercased()
        let helper = ServiceHelper { arguments, input in
            switch arguments.first {
            case "discover", "ensure":
                // Foreground servers have no management socket or instance ID.
                // Only the two lifecycle reports are synthetic.
                var report: [String: Any] = [
                    "state": "ready", "version": 1, "url": url.absoluteString,
                    "deviceId": device, "instanceId": instance,
                ]
                if arguments.first == "ensure" { report["started"] = false }
                return try JSONSerialization.data(withJSONObject: report)
            case "api":
                guard arguments.count == 8, arguments[4] == instance, let end = input.firstIndex(of: 10) else {
                    throw ServiceFailure.invalidRequest
                }
                return try await request(arguments[6], body: input.suffix(from: end + 1))
            default:
                throw ServiceFailure.denied
            }
        }
        return LocalService(helper: helper, target: .profile(profile), launch: launch)
    }

    private func request(_ method: String, body: Data) async throws -> Data {
        var request = URLRequest(url: url.appending(path: "v1/" + method))
        request.httpMethod = "POST"
        request.httpBody = body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        let config = URLSessionConfiguration.ephemeral
        config.connectionProxyDictionary = [:]
        config.urlCredentialStorage = nil
        config.httpCookieStorage = nil
        config.urlCache = nil
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }
        let (data, response) = try await session.data(for: request, delegate: NoRedirects())
        let status = (response as? HTTPURLResponse)?.statusCode
        // Verify an actual head conflict separately from client-side rejection.
        // Keep arbitrary server messages and the owner token out of diagnostics.
        if status == 409, let error = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
            let problem = error["error"] as? [String: Any], problem["code"] as? String == "stale_turn"
        {
            throw LilCodeAPI.Failure.server(status: 409, code: "stale_turn", message: nil)
        }
        guard status == 200 else { throw ServiceFailure.denied }
        return data
    }

    private final class NoRedirects: NSObject, URLSessionTaskDelegate {
        func urlSession(
            _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest
        ) async -> URLRequest? { nil }
    }
}
