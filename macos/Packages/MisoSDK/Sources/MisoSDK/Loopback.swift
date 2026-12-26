import Foundation
import HTTPTypes
import OpenAPIRuntime
import Synchronization

extension MisoAPI {
    /// Connect to one numeric HTTP loopback socket. No discovery, implicit
    /// handshake or automatic replay of a failed mutation.
    public init(loopback url: URL, token: String) throws {
        guard let host = url.host, let port = url.port, (1...65535).contains(port),
            url.baseURL == nil, !token.isEmpty, token.utf8.allSatisfy({ (33...126).contains($0) })
        else { throw Failure.invalidRequest }

        let octets = host.split(separator: ".", omittingEmptySubsequences: false)
        let ipv4 =
            octets.count == 4 && octets.first == "127"
            && octets.allSatisfy { UInt8($0).map(String.init) == String($0) }
        let origin = "http://\(ipv4 ? host : "[::1]"):\(port)"
        guard url.absoluteString == origin || url.absoluteString == origin + "/" else {
            throw Failure.invalidRequest
        }
        self.init(serverURL: url, transport: LoopbackTransport(url: url, token: token))
    }
}

private final class LoopbackTransport: ClientTransport {
    private typealias Failure = MisoAPI.Failure
    private let url: URL
    private let token: String
    private let session: URLSession

    init(url: URL, token: String) {
        self.url = url
        self.token = token
        let configuration = URLSessionConfiguration.ephemeral
        configuration.connectionProxyDictionary = [:]
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.waitsForConnectivity = false
        session = URLSession(configuration: configuration)
    }

    deinit { session.finishTasksAndInvalidate() }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        let stream = request.method == .get
        guard baseURL == url, let path = request.path, path.hasPrefix("/v1/") else {
            throw Failure.invalidRequest
        }
        let destination: URL
        if stream {
            guard path.hasPrefix("/v1/events?after="), !path.contains("&"), !path.contains("#"),
                let endpoint = URL(string: path, relativeTo: url)?.absoluteURL
            else { throw Failure.invalidRequest }
            destination = endpoint
        } else {
            guard request.method == .post,
                path.dropFirst(4).split(separator: ".", omittingEmptySubsequences: false).allSatisfy({ part in
                    !part.isEmpty && part.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber) }
                })
            else { throw Failure.invalidRequest }
            destination = url.appending(path: String(path.dropFirst()))
        }
        var outbound = URLRequest(url: destination)
        outbound.httpMethod = request.method.rawValue
        outbound.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        outbound.setValue(request.headerFields[.accept], forHTTPHeaderField: "Accept")
        if let body {
            outbound.setValue(request.headerFields[.contentType], forHTTPHeaderField: "Content-Type")
            guard let input = try? await Data(collecting: body, upTo: 1 << 20) else {
                try Task.checkCancellation()
                throw Failure.invalidRequest
            }
            outbound.httpBody = input
        }
        let policy = DirectOnly()
        do {
            try Task.checkCancellation()
            let (bytes, response) = try await session.bytes(for: outbound, delegate: policy)
            guard let http = response as? HTTPURLResponse, http.url == outbound.url else {
                bytes.task.cancel()
                throw Failure.invalidResponse
            }
            var metadata = HTTPResponse(status: .init(code: http.statusCode))
            metadata.headerFields[.contentType] = http.value(forHTTPHeaderField: "Content-Type")
            if stream && http.statusCode == 200 {
                guard http.mimeType == "text/event-stream" else {
                    bytes.task.cancel()
                    throw Failure.invalidResponse
                }
                return (metadata, HTTPBody(EventLines(bytes), length: .unknown, iterationBehavior: .single))
            }

            defer { bytes.task.cancel() }
            let limit = http.statusCode == 200 ? 64 << 20 : 8192
            let oversized: Failure =
                http.statusCode == 200
                ? .invalidResponse : .server(status: http.statusCode, code: nil, message: nil)
            guard http.expectedContentLength <= limit else { throw oversized }
            var data: [UInt8] = []
            if http.expectedContentLength > 0 { data.reserveCapacity(Int(http.expectedContentLength)) }
            for try await byte in bytes {
                guard data.count < limit else { throw oversized }
                data.append(byte)
            }
            try Task.checkCancellation()
            if http.statusCode != 200 {
                // Never promote a reflected bearer credential or an arbitrary
                // redirect/error document into a user-visible server failure.
                guard
                    let problem = try? JSONDecoder().decode(Components.Schemas.Failure.self, from: Data(data))
                        .error,
                    [problem.code, problem.message].allSatisfy({
                        !$0.contains(token) && $0.rangeOfCharacter(from: .controlCharacters) == nil
                    })
                else { return (metadata, nil) }
                throw Failure.server(status: http.statusCode, code: problem.code, message: problem.message)
            }
            return (metadata, HTTPBody(data))
        } catch {
            try Task.checkCancellation()
            if let status = policy.challengeStatus.withLock({ $0 }) {
                throw Failure.server(status: status, code: nil, message: nil)
            }
            throw error as? Failure ?? Failure.transport
        }
    }
}

private final class DirectOnly: NSObject, URLSessionTaskDelegate {
    let challengeStatus = Mutex<Int?>(nil)

    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest
    ) async -> URLRequest? { nil }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge
    ) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        // Rejecting only the protection space can replay the request. Cancel
        // this attempt and preserve the rejection independently of task cancellation.
        challengeStatus.withLock { $0 = (challenge.failureResponse as? HTTPURLResponse)?.statusCode ?? 401 }
        return (.cancelAuthenticationChallenge, nil)
    }
}
